//! The playback pipeline: fetch, decrypt, demux, decode, and hand PCM to the sink.
//!
//! A track runs as two cooperating tasks:
//!
//! * an async *producer* that walks the segment list, fetching and decrypting one
//!   segment at a time into a bounded [`SegmentFeed`];
//! * a *blocking decoder thread* that pulls bytes from the feed through a
//!   non-seekable `symphonia` media source and pushes decoded PCM to the sink.
//!
//! Seeking restarts the pair at the segment containing the target position, which
//! is what HLS supports: segments carry their own initialisation section, so a
//! decoder can start cold at any segment boundary.

use crate::cancel::CancelToken;
use crate::cipher::SegmentContext;
use crate::decode::{MediaDecoder, PcmChunk};
use crate::error::{NativeError, Result};
use crate::fetch::Fetcher;
use crate::hls::{InitSection, MediaPlaylist, Segment};
use crate::sink::{AudioSink, SinkFormat};
use crate::source::MediaSource;
use crate::state::PlaybackState;
use am_playback::PlaybackEvent;
use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use symphonia::core::io::{MediaSource as SymphoniaMediaSource, ReadOnlySource};
use tokio::sync::broadcast;
use tracing::debug;

/// Shared services a track needs while playing.
pub struct PipelineContext {
    /// Fetches playlists, keys, and segments.
    pub fetcher: Arc<Fetcher>,
    /// Receives decoded PCM.
    pub sink: Arc<dyn AudioSink>,
    /// Transport state shared with the backend.
    pub state: Arc<PlaybackState>,
    /// Playback event channel.
    pub events: broadcast::Sender<PlaybackEvent>,
    /// Optional per-track cancel token that survives seeks within the same
    /// track, so whole-track prefetching isn't aborted when the user seeks
    /// twice in a row.
    pub track_cancel: Option<Arc<CancelToken>>,
}

impl PipelineContext {
    fn emit(&self, event: PlaybackEvent) {
        let _ = self.events.send(event);
    }
}

/// Play `media` from `start_ms`, returning when the track is decoded or cancelled.
///
/// The returned future resolves with `Ok(())` after the final PCM chunk has been
/// queued; the backend decides when playback has actually drained.
pub async fn play_source(
    ctx: &PipelineContext,
    media: MediaSource,
    start_ms: u64,
    cancel: Arc<CancelToken>,
) -> Result<()> {
    ctx.emit(PlaybackEvent::Buffering);

    match media {
        MediaSource::Container(url) => {
            debug!(url = %url, start_ms, "opening container source");
            let bytes = ctx.fetcher.bytes(&url, None).await?;
            ctx.emit(PlaybackEvent::Buffered(u64::MAX));
            let extension = url
                .path()
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_ascii_lowercase());

            let blocking = BlockingContext {
                sink: Arc::clone(&ctx.sink),
                state: Arc::clone(&ctx.state),
                events: ctx.events.clone(),
                cancel: Arc::clone(&cancel),
            };

            tokio::task::spawn_blocking(move || {
                blocking.run(
                    Box::new(Cursor::new(bytes.to_vec())),
                    extension,
                    StartPoint::Seek(start_ms),
                )
            })
            .await
            .map_err(|join| NativeError::Decode(format!("decoder thread failed: {join}")))??;

            ctx.emit(PlaybackEvent::Position(
                ctx.state.position_ms(ctx.sink.delivered_frames()),
            ));
            Ok(())
        }
        MediaSource::Hls(url) => play_hls(ctx, &url, start_ms, cancel).await,
    }
}

/// Where the decoder should start relative to the bytes it is given.
#[derive(Debug, Clone, Copy)]
enum StartPoint {
    /// The source is seekable; seek to this position.
    Seek(u64),
    /// The source starts at a segment boundary; drop this many milliseconds of audio.
    Skip(u64),
}

async fn play_hls(
    ctx: &PipelineContext,
    url: &url::Url,
    start_ms: u64,
    cancel: Arc<CancelToken>,
) -> Result<()> {
    let (_, playlist) = ctx.fetcher.load_media_playlist(url).await?;
    let index = playlist.segment_index_at(start_ms).ok_or_else(|| {
        NativeError::Manifest(format!("playlist for {url} has no playable segments"))
    })?;
    // Reject undecryptable DRM-protected streams before fetching anything: a
    // single clear error beats a failed segment download. A registered DRM
    // cipher provider (a CDM bridge) marks its keys as handled here.
    ctx.fetcher
        .assert_playable_from(&playlist, index)?;

    let segment_start = playlist.segment_start_ms(index);
    let skip_ms = start_ms.saturating_sub(segment_start);

    debug!(
        segment = index,
        segment_start, skip_ms, "starting HLS playback at a segment boundary"
    );

    // Report whatever is already cached in RAM right away (e.g. instant 100% on seek).
    let total_ms: u64 = playlist
        .segments
        .iter()
        .map(|s| s.duration_ms)
        .sum();
    let initial_cached_ms = cached_duration_ms(&playlist, &ctx.fetcher);
    ctx.emit(PlaybackEvent::Buffered(initial_cached_ms));

    let feed = Arc::new(SegmentFeed::new());
    let first_ready = Arc::new(tokio::sync::Notify::new());
    let producer = tokio::spawn(produce_segments(
        Arc::clone(&ctx.fetcher),
        playlist.clone(),
        index,
        Arc::clone(&feed),
        Arc::clone(&first_ready),
        ctx.events.clone(),
        Arc::clone(&cancel),
    ));

    // Warm the rest of the track's segments into `Fetcher`'s in-memory cache
    // once the first segment is pushed, using a single coalesced HTTP Range
    // request when all segments live in one `.m4a` file.
    //
    // Scoped to `track_cancel` (survives seeks within the same track!) and
    // guarded by `claim_prefetch` so seeking twice in a row never aborts or
    // duplicates the whole-track download.
    if ctx.fetcher.claim_prefetch(url) {
        let prefetch_cancel = ctx
            .track_cancel
            .clone()
            .unwrap_or_else(|| Arc::clone(&cancel));
        tokio::spawn(prefetch_track_segments(
            Arc::clone(&ctx.fetcher),
            url.clone(),
            playlist.clone(),
            index,
            total_ms,
            Arc::clone(&first_ready),
            ctx.events.clone(),
            prefetch_cancel,
        ));
    }

    let reader = FeedReader::new(Arc::clone(&feed));
    let sink = Arc::clone(&ctx.sink);
    let state = Arc::clone(&ctx.state);
    let events = ctx.events.clone();
    let decode_cancel = Arc::clone(&cancel);

    let decoder = tokio::task::spawn_blocking(move || {
        let blocking = BlockingContext {
            sink,
            state,
            events,
            cancel: decode_cancel,
        };
        blocking.run(
            Box::new(ReadOnlySource::new(reader)),
            Some("m4a".to_string()),
            StartPoint::Skip(skip_ms),
        )
    });

    tokio::pin!(decoder);

    tokio::select! {
        joined = &mut decoder => {
            // The decoder is done; stop a producer that is still downloading.
            producer.abort();
            let _ = producer.await;
            feed.abort();
            match joined {
                Ok(result) => result,
                Err(join) => Err(NativeError::Decode(format!("decoder thread failed: {join}"))),
            }
        }
        _ = cancel.cancelled() => {
            producer.abort();
            feed.abort();
            let _ = decoder.await;
            let _ = producer.await;
            Err(NativeError::Aborted)
        }
    }
}

/// Warm all uncached segments of the active playlist into `Fetcher`'s byte
/// cache so seeking anywhere in the track is instant.
///
/// Waits until the first segment has been pushed so background downloads never
/// compete with initial playback or a seek's own segment. When every segment
/// shares a single `.m4a` URL with byte ranges (Apple Music's standard HLS
/// format), fetches the whole remaining range in **one** HTTP request and
/// slices it into the cache for every segment.
fn cached_duration_ms(playlist: &MediaPlaylist, fetcher: &Fetcher) -> u64 {
    playlist
        .segments
        .iter()
        .filter(|s| {
            fetcher.is_cached(&s.uri, s.byte_range)
                || fetcher.decrypted_bytes(&s.uri, s.byte_range).is_some()
        })
        .map(|s| s.duration_ms)
        .sum()
}

#[allow(clippy::too_many_arguments)]
async fn prefetch_track_segments(
    fetcher: Arc<Fetcher>,
    playlist_url: url::Url,
    playlist: MediaPlaylist,
    start_index: usize,
    total_ms: u64,
    first_ready: Arc<tokio::sync::Notify>,
    events: broadcast::Sender<PlaybackEvent>,
    cancel: Arc<CancelToken>,
) {
    // Only prefetch HTTP(S) playlists; local files are already instant.
    let Some(first_seg) = playlist.segments.first() else {
        fetcher.release_prefetch(&playlist_url);
        return;
    };
    if !matches!(first_seg.uri.scheme(), "http" | "https") {
        fetcher.release_prefetch(&playlist_url);
        return;
    }

    // Never compete with the active seek/start segment.
    tokio::select! {
        _ = first_ready.notified() => {}
        _ = cancel.cancelled() => {
            fetcher.release_prefetch(&playlist_url);
            return;
        }
    }
    if cancel.is_cancelled() {
        fetcher.release_prefetch(&playlist_url);
        return;
    }

    let uncached: Vec<&Segment> = playlist
        .segments
        .iter()
        .filter(|seg| !fetcher.is_cached(&seg.uri, seg.byte_range))
        .collect();
    if uncached.is_empty() {
        return;
    }

    // Fast path: single-file byte-range HLS (e.g. Apple Music `28:ctrp256`).
    // Download all uncached segments in ONE coalesced HTTP Range request.
    let common_uri = &uncached[0].uri;
    let single_file = uncached
        .iter()
        .all(|seg| &seg.uri == common_uri && seg.byte_range.is_some());
    if single_file {
        let min_offset = uncached
            .iter()
            .filter_map(|s| s.byte_range.map(|r| r.offset))
            .min()
            .unwrap_or(0);
        let max_end = uncached
            .iter()
            .filter_map(|s| s.byte_range.map(|r| r.offset.saturating_add(r.length)))
            .max()
            .unwrap_or(0);
        let span = max_end.saturating_sub(min_offset);
        if span > 0 && span <= 32 * 1024 * 1024 {
            let full_range = crate::hls::ByteRange {
                offset: min_offset,
                length: span,
            };
            let base_ms = cached_duration_ms(&playlist, &fetcher);
            let remaining_ms = total_ms.saturating_sub(base_ms);
            let progress_events = events.clone();
            let mut last_emitted_ms = base_ms;
            let fetched = tokio::select! {
                res = fetcher.fetch_raw_range_with_progress(
                    common_uri,
                    Some(full_range),
                    move |received, expected| {
                        if expected > 0 {
                            let added = (u128::from(remaining_ms) * u128::from(received)
                                / u128::from(expected)) as u64;
                            let buffered = base_ms.saturating_add(added).min(total_ms);
                            if buffered.saturating_sub(last_emitted_ms) >= 1_000
                                || buffered >= total_ms
                            {
                                last_emitted_ms = buffered;
                                let _ = progress_events.send(PlaybackEvent::Buffered(buffered));
                            }
                        }
                    },
                ) => Some(res),
                _ = cancel.cancelled() => None,
            };
            if let Some(Ok(blob)) = fetched {
                if cancel.is_cancelled() {
                    fetcher.release_prefetch(&playlist_url);
                    return;
                }
                for seg in uncached {
                    if let Some(r) = seg.byte_range {
                        let rel_start = r.offset.saturating_sub(min_offset) as usize;
                        let rel_end = rel_start.saturating_add(r.length as usize);
                        if rel_end <= blob.len() {
                            fetcher.insert_cached_bytes(
                                &seg.uri,
                                Some(r),
                                bytes::Bytes::copy_from_slice(&blob[rel_start..rel_end]),
                            );
                        }
                    }
                }
                let _ = events.send(PlaybackEvent::Buffered(total_ms));
                debug!(
                    bytes = blob.len(),
                    segments = playlist.segments.len(),
                    "coalesced whole-track prefetch complete"
                );
                return;
            }
            if cancel.is_cancelled() {
                fetcher.release_prefetch(&playlist_url);
                return;
            }
        }
    }

    // Fallback for multi-file HLS playlists: 4× concurrent segment fetches.
    let mut order: Vec<usize> = ((start_index + 1)..playlist.segments.len()).collect();
    order.extend(0..start_index);

    let semaphore = Arc::new(tokio::sync::Semaphore::new(4));
    let mut handles = Vec::with_capacity(order.len());

    for seg_idx in order {
        if cancel.is_cancelled() {
            break;
        }
        let Ok(permit) = semaphore.clone().acquire_owned().await else {
            break;
        };
        if cancel.is_cancelled() {
            break;
        }
        let fetcher = Arc::clone(&fetcher);
        let cancel = Arc::clone(&cancel);
        let uri = playlist.segments[seg_idx].uri.clone();
        let range = playlist.segments[seg_idx].byte_range;
        handles.push(tokio::spawn(async move {
            let _permit = permit;
            if !cancel.is_cancelled() {
                let _ = fetcher.bytes(&uri, range).await;
            }
        }));
    }

    for handle in handles {
        if cancel.is_cancelled() {
            handle.abort();
        } else {
            let _ = handle.await;
        }
    }
}

/// Walk the segment list from `start_index`, decrypting into `feed`.
async fn produce_segments(
    fetcher: Arc<Fetcher>,
    playlist: MediaPlaylist,
    start_index: usize,
    feed: Arc<SegmentFeed>,
    first_ready: Arc<tokio::sync::Notify>,
    events: broadcast::Sender<PlaybackEvent>,
    cancel: Arc<CancelToken>,
) -> Result<()> {
    let mut last_init: Option<InitSection> = None;

    for (idx, segment) in playlist.segments[start_index..].iter().enumerate() {
        if cancel.is_cancelled() {
            feed.abort();
            return Err(NativeError::Aborted);
        }

        // Backpressure: keep at most ~1 MiB (~3 segments) unread ahead of the
        // decoder so we don't burn CPU/CDM locks decrypting 25 segments ahead
        // while the user may seek again.
        while idx >= 2 && feed.unread_bytes() > 1024 * 1024 {
            if cancel.is_cancelled() {
                feed.abort();
                return Err(NativeError::Aborted);
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(25)) => {}
                _ = cancel.cancelled() => {
                    feed.abort();
                    return Err(NativeError::Aborted);
                }
            }
        }

        if let Err(err) = push_segment(&fetcher, segment, &mut last_init, &feed).await {
            feed.fail(err.to_string());
            return Err(err);
        }

        if idx == 0 {
            let _ = events.send(PlaybackEvent::Buffered(cached_duration_ms(
                &playlist, &fetcher,
            )));
            first_ready.notify_one();
        }
    }

    feed.finish();
    Ok(())
}

async fn push_segment(
    fetcher: &Fetcher,
    segment: &Segment,
    last_init: &mut Option<InitSection>,
    feed: &SegmentFeed,
) -> Result<()> {
    // The cipher is resolved first so that init sections which need DRM
    // processing can pass through it (see `SegmentCipher::decrypts_init`).
    let cipher = fetcher.cipher_for(&segment.keys).await?;

    if let Some(init) = &segment.init
        && last_init.as_ref() != Some(init)
    {
        let init_bytes = if let Some(cached) = fetcher.decrypted_bytes(&init.uri, init.byte_range) {
            cached
        } else {
            let raw = fetcher.bytes(&init.uri, init.byte_range).await?;
            let processed = if cipher.decrypts_init() {
                bytes::Bytes::from(cipher.decrypt_init(&raw)?)
            } else {
                raw
            };
            fetcher.insert_decrypted_bytes(&init.uri, init.byte_range, processed.clone());
            processed
        };
        feed.push(&init_bytes);
        *last_init = Some(init.clone());
    }

    let plaintext = if let Some(cached) = fetcher.decrypted_bytes(&segment.uri, segment.byte_range)
    {
        cached
    } else {
        let payload = fetcher.bytes(&segment.uri, segment.byte_range).await?;
        let decrypted = bytes::Bytes::from(cipher.decrypt(&context_for(segment), &payload)?);
        fetcher.insert_decrypted_bytes(&segment.uri, segment.byte_range, decrypted.clone());
        decrypted
    };
    feed.push(&plaintext);

    debug!(
        sequence = segment.sequence,
        bytes = plaintext.len(),
        cipher = cipher.name(),
        "segment ready"
    );
    Ok(())
}

fn context_for(segment: &Segment) -> SegmentContext {
    SegmentContext {
        sequence: segment.sequence,
        iv: segment.playable_key().and_then(|key| key.iv),
    }
}

/// Byte stream assembled by the producer and consumed by the decoder thread.
#[derive(Debug, Default)]
struct SegmentFeed {
    inner: Mutex<FeedState>,
    signal: Condvar,
}

#[derive(Debug, Default)]
struct FeedState {
    data: VecDeque<u8>,
    finished: bool,
    failure: Option<String>,
    aborted: AtomicBool,
}

impl SegmentFeed {
    fn new() -> Self {
        Self::default()
    }

    fn unread_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .data
            .len()
    }

    fn push(&self, bytes: &[u8]) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.data.extend(bytes);
        drop(state);
        self.signal.notify_all();
    }

    fn finish(&self) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.finished = true;
        drop(state);
        self.signal.notify_all();
    }

    fn fail(&self, message: String) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.failure = Some(message);
        state.finished = true;
        drop(state);
        self.signal.notify_all();
    }

    fn abort(&self) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.aborted.store(true, Ordering::SeqCst);
        state.finished = true;
        drop(state);
        self.signal.notify_all();
    }

    #[cfg(test)]
    fn is_aborted(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .aborted
            .load(Ordering::SeqCst)
    }

    fn wait(&self) {
        let state = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _unused = self.signal.wait_timeout(state, Duration::from_millis(50));
    }
}

/// Blocking `Read` over a [`SegmentFeed`] for `symphonia`.
struct FeedReader {
    feed: Arc<SegmentFeed>,
}

impl FeedReader {
    fn new(feed: Arc<SegmentFeed>) -> Self {
        Self { feed }
    }
}

impl Read for FeedReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        loop {
            {
                let mut state = self
                    .feed
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());

                if state.aborted.load(Ordering::SeqCst) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "playback cancelled",
                    ));
                }
                if let Some(failure) = &state.failure {
                    return Err(std::io::Error::other(failure.clone()));
                }
                if !state.data.is_empty() {
                    let available = state.data.len().min(buffer.len());
                    let (front, back) = state.data.as_slices();
                    let from_front = available.min(front.len());
                    buffer[..from_front].copy_from_slice(&front[..from_front]);
                    if from_front < available {
                        let rem = available - from_front;
                        buffer[from_front..available].copy_from_slice(&back[..rem]);
                    }
                    state.data.drain(..available);
                    return Ok(available);
                }
                if state.finished {
                    return Ok(0);
                }
            }

            self.feed.wait();
        }
    }
}

/// Sink-facing half of the pipeline, run on a blocking thread.
struct BlockingContext {
    sink: Arc<dyn AudioSink>,
    state: Arc<PlaybackState>,
    events: broadcast::Sender<PlaybackEvent>,
    cancel: Arc<CancelToken>,
}

impl BlockingContext {
    fn emit(&self, event: PlaybackEvent) {
        let _ = self.events.send(event);
    }

    fn run(
        &self,
        source: Box<dyn SymphoniaMediaSource>,
        hint: Option<String>,
        start: StartPoint,
    ) -> Result<()> {
        let mut decoder = MediaDecoder::open(source, hint.as_deref())?;

        if let StartPoint::Seek(position_ms) = start
            && position_ms > 0
        {
            decoder.seek_ms(position_ms)?;
        }

        let mut skip = match start {
            StartPoint::Skip(skip_ms) => {
                // Skip compressed packets without running the AAC decoder until
                // ~60 ms before the target, then trim the tiny remainder in PCM.
                let remaining_ms = decoder.skip_packets_ms(skip_ms)?;
                Skip::new(remaining_ms)
            }
            StartPoint::Seek(_) => Skip::new(0),
        };
        let mut configured = false;

        while let Some(chunk) = decoder.next_chunk()? {
            if self.cancel.is_cancelled() {
                return Err(NativeError::Aborted);
            }

            if !configured {
                let format = SinkFormat::new(chunk.sample_rate, chunk.channels);
                self.sink.configure(format)?;
                self.state.set_sample_rate(format.sample_rate);
                self.emit(PlaybackEvent::Playing);
                configured = true;
            }

            let chunk = match skip.apply(chunk) {
                Some(chunk) => chunk,
                None => continue,
            };

            self.sink.push_blocking(&chunk.samples, &self.cancel)?;
        }

        self.sink.mark_end();
        debug!("decoder reached end of stream");
        Ok(())
    }
}

/// Skips the leading audio of a track that starts mid-segment.
///
/// HLS playback begins at a segment boundary, so the first moments of that
/// segment are usually in the past. The frame count is derived once the decoder
/// reports the stream's sample rate.
#[derive(Debug, Clone, Copy)]
struct Skip {
    pending_ms: u64,
    frames_remaining: Option<u64>,
}

impl Skip {
    /// Skip `ms` of audio from the start of the stream.
    fn new(ms: u64) -> Self {
        Self {
            pending_ms: ms,
            frames_remaining: None,
        }
    }

    /// Drop the skipped frames from `chunk`, or return `None` if all of it goes.
    fn apply(&mut self, chunk: PcmChunk) -> Option<PcmChunk> {
        let rate = u64::from(chunk.sample_rate.max(1));
        let channels = usize::from(chunk.channels.max(1));

        let remaining = match self.frames_remaining {
            Some(remaining) => remaining,
            None => {
                let frames = self.pending_ms.saturating_mul(rate) / 1000;
                self.pending_ms = 0;
                self.frames_remaining = Some(frames);
                frames
            }
        };

        if remaining == 0 {
            return Some(chunk);
        }

        let frames = chunk.frames() as u64;
        if remaining >= frames {
            self.frames_remaining = Some(remaining - frames);
            return None;
        }

        self.frames_remaining = Some(0);
        let drop_frames = remaining as usize;
        Some(PcmChunk {
            sample_rate: chunk.sample_rate,
            channels: chunk.channels,
            samples: chunk.samples[drop_frames * channels..].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::RecordingSink;

    #[test]
    fn trims_leading_frames_across_chunks() {
        // 10 ms at 1 kHz is 10 frames.
        let mut skip = Skip::new(10);

        let first = PcmChunk {
            sample_rate: 1_000,
            channels: 1,
            samples: vec![1.0; 4],
        };
        assert!(skip.apply(first).is_none(), "the first 4 frames are skipped");

        let second = PcmChunk {
            sample_rate: 1_000,
            channels: 1,
            samples: (0..10).map(|i| i as f32).collect(),
        };
        let trimmed = skip.apply(second).unwrap();
        assert_eq!(trimmed.samples, vec![6.0, 7.0, 8.0, 9.0]);

        // Once satisfied, later chunks pass through untouched.
        let third = PcmChunk {
            sample_rate: 1_000,
            channels: 1,
            samples: vec![42.0, 43.0],
        };
        assert_eq!(skip.apply(third).unwrap().samples, vec![42.0, 43.0]);
    }

    #[test]
    fn zero_skip_passes_audio_through() {
        let mut skip = Skip::new(0);
        let chunk = PcmChunk {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![1.0; 4],
        };
        assert_eq!(skip.apply(chunk).unwrap().samples.len(), 4);
    }

    #[test]
    fn skip_respects_stereo_interleaving() {
        let mut skip = Skip::new(1); // 1 ms at 2 kHz is 2 frames
        let chunk = PcmChunk {
            sample_rate: 2_000,
            channels: 2,
            samples: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
        };
        // Two frames (four samples) are dropped.
        assert_eq!(skip.apply(chunk).unwrap().samples, vec![4.0, 5.0]);
    }

    #[test]
    fn feed_reports_end_of_stream_and_abort() {
        let feed = Arc::new(SegmentFeed::new());
        feed.push(b"hello ");
        feed.push(b"world");
        feed.finish();

        let mut reader = FeedReader::new(Arc::clone(&feed));
        let mut buffer = [0u8; 16];
        let read = reader.read(&mut buffer).unwrap();
        assert_eq!(&buffer[..read], b"hello world");

        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).unwrap();
        assert!(rest.is_empty());

        let aborted = Arc::new(SegmentFeed::new());
        aborted.abort();
        let mut reader = FeedReader::new(Arc::clone(&aborted));
        assert!(reader.read(&mut buffer).is_err());
        assert!(aborted.is_aborted());
    }

    #[test]
    fn feed_surfaces_producer_failures() {
        let feed = Arc::new(SegmentFeed::new());
        feed.fail("segment 500".to_string());

        let mut reader = FeedReader::new(Arc::clone(&feed));
        let err = reader.read(&mut [0u8; 8]).unwrap_err();
        assert!(err.to_string().contains("segment 500"));
    }

    #[test]
    fn recording_sink_receives_trimmed_audio() {
        let sink = Arc::new(RecordingSink::new(16));
        sink.configure(SinkFormat::new(1_000, 1)).unwrap();

        let mut skip = Skip::new(5);
        let chunk = PcmChunk {
            sample_rate: 1_000,
            channels: 1,
            samples: (0..10).map(|i| i as f32).collect(),
        };
        let trimmed = skip.apply(chunk).unwrap();
        sink.push_blocking(&trimmed.samples, &CancelToken::new())
            .unwrap();

        assert_eq!(sink.captured(), vec![5.0, 6.0, 7.0, 8.0, 9.0]);
        assert_eq!(sink.delivered_frames(), 5);
    }
}
