//! [`NativeBackend`]: the `PlaybackBackend` implementation that drives the
//! native pipeline.
//!
//! Responsibilities kept here (and nowhere else) are the transport contract:
//! track lifecycle, cancellation of a superseded track, position reporting, and
//! translating pipeline results into [`PlaybackEvent`]s for `am-core`.

use crate::cancel::CancelToken;
use crate::error::{NativeError, Result};
use crate::fetch::Fetcher;
use crate::pipeline::{play_source, PipelineContext};
use crate::sink::{AudioSink, RecordingSink};
use crate::source::{MediaSource, StreamResolver};
use crate::state::PlaybackState;
use am_playback::{PlaybackBackend, PlaybackError, PlaybackEvent, Result as PlaybackResult, TrackRef};
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

/// How often position events are emitted while playing.
const POSITION_INTERVAL: Duration = Duration::from_millis(200);

/// How often the tracker checks whether buffered audio has drained.
const DRAIN_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Channel capacity for playback events.
const EVENT_CAPACITY: usize = 128;

/// Playback backend that resolves, streams, decodes, and renders audio in Rust.
///
/// Build one with [`NativeBackend::new`] or [`NativeBackend::builder`]:
///
/// ```no_run
/// # use am_backend_native::{NativeBackend, StaticResolver};
/// # async fn build() -> Result<(), am_playback::PlaybackError> {
/// let mut resolver = StaticResolver::new();
/// resolver.insert_url("1440833098", "https://example.test/song.m3u8").unwrap();
///
/// let backend = NativeBackend::builder()
///     .resolver(resolver)
///     .recording_sink()
///     .build();
/// # let _ = backend;
/// # Ok(())
/// # }
/// ```
pub struct NativeBackend {
    inner: Arc<Inner>,
}

struct Inner {
    resolver: Arc<dyn StreamResolver>,
    fetcher: Arc<Fetcher>,
    sink: Arc<dyn AudioSink>,
    state: Arc<PlaybackState>,
    events: broadcast::Sender<PlaybackEvent>,
    current: Mutex<Option<TrackRef>>,
    resolved: Mutex<std::collections::HashMap<TrackRef, crate::source::MediaSource>>,
    /// Cancel token scoped to the active track (survives seeks within the same track).
    track_cancel: Mutex<Option<(TrackRef, Arc<CancelToken>)>>,
    /// Single active next-track prefetch task (aborted when a newer prefetch supersedes it).
    prefetch_task: Mutex<Option<JoinHandle<()>>>,
    /// Monotonic counter incremented on every `start_track` / `shutdown` so stale
    /// in-flight track switches bail out instead of clobbering newer skips.
    generation: AtomicU64,
    /// Serializes `stop_active` + spawning the new pipeline so two concurrent
    /// skips can never interleave and leak a running decoder task.
    switch_lock: AsyncMutex<()>,
    active: Mutex<Option<ActiveTrack>>,
    shutting_down: AtomicBool,
}

/// A running track: its cancellation token and the tasks driving it.
struct ActiveTrack {
    cancel: Arc<CancelToken>,
    playback: JoinHandle<()>,
    tracker: JoinHandle<()>,
}

impl Inner {
    /// Cancel and drop whatever is currently playing.
    async fn stop_active(&self) {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();

        if let Some(active) = active {
            active.cancel.cancel();
            // Flush immediately to wake any decoder blocked on a full PCM queue
            // instead of waiting for the condvar timeout.
            self.sink.flush();
            let _ = active.playback.await;
            active.tracker.abort();
            let _ = active.tracker.await;
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(task) = self
            .prefetch_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            task.abort();
        }
        if let Some((_, cancel)) = self
            .track_cancel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            cancel.cancel();
        }
        if let Some(active) = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            active.cancel.cancel();
            active.playback.abort();
            active.tracker.abort();
        }
    }
}

/// Builder for [`NativeBackend`].
pub struct NativeBackendBuilder {
    resolver: Option<Arc<dyn StreamResolver>>,
    fetcher: Fetcher,
    sink: Option<Arc<dyn AudioSink>>,
    initial_volume: f32,
}

impl Default for NativeBackendBuilder {
    fn default() -> Self {
        Self {
            resolver: None,
            fetcher: Fetcher::new(),
            sink: None,
            initial_volume: 1.0,
        }
    }
}

impl NativeBackendBuilder {
    /// Supplie the resolver that maps tracks to stream URLs.
    pub fn resolver<R: StreamResolver + 'static>(mut self, resolver: R) -> Self {
        self.resolver = Some(Arc::new(resolver));
        self
    }

    /// Supply an already-shared resolver.
    pub fn shared_resolver(mut self, resolver: Arc<dyn StreamResolver>) -> Self {
        self.resolver = Some(resolver);
        self
    }

    /// Use an in-memory sink instead of the sound card.
    ///
    /// Intended for tests, CI, and headless verification of the pipeline.
    pub fn recording_sink(mut self) -> Self {
        self.sink = Some(Arc::new(RecordingSink::default()));
        self
    }

    /// Use `sink` for audio output.
    pub fn sink<S: AudioSink + 'static>(mut self, sink: S) -> Self {
        self.sink = Some(Arc::new(sink));
        self
    }

    /// Supply an already-shared sink.
    pub fn shared_sink(mut self, sink: Arc<dyn AudioSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    /// Use the default audio device.
    #[cfg(feature = "audio-output")]
    pub fn device_sink(mut self) -> Self {
        self.sink = Some(Arc::new(crate::sink::CpalSink::new()));
        self
    }

    /// Replace the HTTP client used for playlist and segment requests.
    pub fn fetcher(mut self, fetcher: Fetcher) -> Self {
        self.fetcher = fetcher;
        self
    }

    /// Set the initial output volume (`0.0..=1.0`).
    pub fn volume(mut self, volume: f32) -> Self {
        self.initial_volume = volume.clamp(0.0, 1.0);
        self
    }

    /// Build the backend.
    ///
    /// # Panics
    ///
    /// Panics when no resolver was supplied: without one every `play` call would
    /// fail, which is a wiring bug rather than a runtime condition.
    pub fn build(self) -> NativeBackend {
        let resolver = self
            .resolver
            .expect("NativeBackend requires a StreamResolver");
        let sink = self.sink.unwrap_or_else(default_sink);

        NativeBackend::from_parts(resolver, self.fetcher, sink, self.initial_volume)
    }
}

/// Default sink: the audio device when built with `audio-output`, otherwise a
/// recording sink that discards audio after buffering it.
fn default_sink() -> Arc<dyn AudioSink> {
    #[cfg(feature = "audio-output")]
    {
        Arc::new(crate::sink::CpalSink::new())
    }
    #[cfg(not(feature = "audio-output"))]
    {
        Arc::new(RecordingSink::default())
    }
}

impl NativeBackend {
    /// Start a builder.
    pub fn builder() -> NativeBackendBuilder {
        NativeBackendBuilder::default()
    }

    /// Create a backend from a resolver, a fetcher, and a sink.
    pub fn from_parts(
        resolver: Arc<dyn StreamResolver>,
        fetcher: Fetcher,
        sink: Arc<dyn AudioSink>,
        initial_volume: f32,
    ) -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let state = Arc::new(PlaybackState::new());
        state.set_volume(initial_volume);
        sink.set_volume(initial_volume);

        Self {
            inner: Arc::new(Inner {
                resolver,
                fetcher: Arc::new(fetcher),
                sink,
                state,
                events,
                current: Mutex::new(None),
                resolved: Mutex::new(std::collections::HashMap::new()),
                track_cancel: Mutex::new(None),
                prefetch_task: Mutex::new(None),
                generation: AtomicU64::new(0),
                switch_lock: AsyncMutex::new(()),
                active: Mutex::new(None),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    /// The sink this backend writes to.
    pub fn sink(&self) -> Arc<dyn AudioSink> {
        Arc::clone(&self.inner.sink)
    }

    /// The currently selected track, if any.
    pub fn current_track(&self) -> Option<TrackRef> {
        self.inner
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Current position derived from delivered frames.
    pub fn position_ms(&self) -> u64 {
        self.inner
            .state
            .position_ms(self.inner.sink.delivered_frames())
    }

    fn ensure_ready(&self) -> Result<()> {
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(NativeError::Aborted);
        }
        Ok(())
    }

    /// Cancel any running track and start `track` at `start_ms`.
    async fn start_track(&self, track: TrackRef, start_ms: u64) -> Result<()> {
        self.ensure_ready()?;

        // Claim a fresh generation immediately so any earlier in-flight
        // `start_track` (still awaiting `resolve`) will bail out when it wakes.
        let epoch = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;

        // Abort any in-flight prefetch and silence the outgoing track right away
        // so rapid skips feel instant and never leak audio from older tracks.
        if let Some(task) = self
            .inner
            .prefetch_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            task.abort();
        }
        if let Some(active) = self
            .inner
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
        {
            active.cancel.cancel();
            self.inner.sink.flush();
        }

        // Reuse the cached MediaSource when seeking/replaying or skipping to a
        // prefetched next track so we skip the `webPlayback` round-trip.
        let cached = self
            .inner
            .resolved
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&track)
            .cloned();

        let media = match cached {
            Some(media) => media,
            None => {
                let media = self.inner.resolver.resolve(&track).await?;
                let mut map = self
                    .inner
                    .resolved
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if map.len() >= 16 {
                    map.clear();
                }
                map.insert(track.clone(), media.clone());
                media
            }
        };

        // Superseded by a newer skip while resolving: exit without touching the
        // newer track's audio pipeline.
        if self.inner.generation.load(Ordering::SeqCst) != epoch {
            debug!(track_id = %track.track_id, "skipping superseded track after resolve");
            return Ok(());
        }

        // Serialize stop + spawn so two skips can never overwrite `active`
        // without cancelling the previous decoder task.
        let _switch_guard = self.inner.switch_lock.lock().await;
        if self.inner.generation.load(Ordering::SeqCst) != epoch
            || self.inner.shutting_down.load(Ordering::SeqCst)
        {
            debug!(track_id = %track.track_id, "skipping superseded track under switch_lock");
            return Ok(());
        }

        self.inner.stop_active().await;
        self.inner.sink.flush();
        let state = &self.inner.state;
        state.set_base_ms(start_ms);
        state.set_ended(false);
        state.set_paused(false);
        self.inner.sink.set_paused(false);
        *self
            .inner
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(track.clone());

        let track_cancel = {
            let mut guard = self
                .inner
                .track_cancel
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((ref active_track, ref token)) = *guard
                && *active_track == track
            {
                Arc::clone(token)
            } else {
                if let Some((_, old)) = guard.take() {
                    old.cancel();
                }
                let fresh = Arc::new(CancelToken::new());
                *guard = Some((track.clone(), Arc::clone(&fresh)));
                fresh
            }
        };

        let cancel = Arc::new(CancelToken::new());
        let ctx = PipelineContext {
            fetcher: Arc::clone(&self.inner.fetcher),
            sink: Arc::clone(&self.inner.sink),
            state: Arc::clone(&self.inner.state),
            events: self.inner.events.clone(),
            track_cancel: Some(track_cancel),
        };

        let playback_cancel = Arc::clone(&cancel);
        let pipeline_cancel = Arc::clone(&cancel);
        let playback = tokio::spawn(async move {
            match play_source(&ctx, media, start_ms, pipeline_cancel).await {
                Ok(()) => debug!("pipeline finished decoding the track"),
                Err(NativeError::Aborted) => debug!("pipeline cancelled"),
                Err(err) => {
                    warn!(error = %err, "pipeline failed");
                    let _ = ctx.events.send(PlaybackEvent::Error(err.to_string()));
                }
            }
            let _ = playback_cancel;
        });

        let tracker = tokio::spawn(track_playback(
            Arc::clone(&self.inner.sink),
            Arc::clone(&self.inner.state),
            self.inner.events.clone(),
        ));

        *self
            .inner
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(ActiveTrack {
            cancel,
            playback,
            tracker,
        });

        info!(track_id = %track.track_id, start_ms, "native playback started");
        Ok(())
    }
}

/// Emit position updates, then a single `TrackEnded` once buffered audio drains.
async fn track_playback(
    sink: Arc<dyn AudioSink>,
    state: Arc<PlaybackState>,
    events: broadcast::Sender<PlaybackEvent>,
) {
    let mut position_ticker = tokio::time::interval(POSITION_INTERVAL);
    let mut drain_ticker = tokio::time::interval(DRAIN_POLL_INTERVAL);

    loop {
        tokio::select! {
            _ = position_ticker.tick() => {
                let position = state.position_ms(sink.delivered_frames());
                let _ = events.send(PlaybackEvent::Position(position));
            }
            _ = drain_ticker.tick() => {
                if sink.is_drained() && !state.ended() {
                    state.set_ended(true);
                    debug!("track drained; reporting end of track");
                    let _ = events.send(PlaybackEvent::TrackEnded);
                    return;
                }
            }
        }
    }
}

#[async_trait]
impl PlaybackBackend for NativeBackend {
    async fn play(&self, track: TrackRef) -> PlaybackResult<()> {
        self.start_track(track, 0).await.map_err(PlaybackError::from)
    }

    async fn pause(&self) -> PlaybackResult<()> {
        self.ensure_ready().map_err(PlaybackError::from)?;
        self.inner.state.set_paused(true);
        self.inner.sink.set_paused(true);
        let _ = self.inner.events.send(PlaybackEvent::Paused);
        Ok(())
    }

    async fn resume(&self) -> PlaybackResult<()> {
        self.ensure_ready().map_err(PlaybackError::from)?;
        if self
            .inner
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_none()
        {
            return Err(PlaybackError::InvalidArgument(
                "no track loaded".to_string(),
            ));
        }
        self.inner.state.set_paused(false);
        self.inner.sink.set_paused(false);
        let _ = self.inner.events.send(PlaybackEvent::Playing);
        Ok(())
    }

    async fn seek(&self, position_ms: u64) -> PlaybackResult<()> {
        self.ensure_ready().map_err(PlaybackError::from)?;
        let track = self.current_track().ok_or_else(|| {
            PlaybackError::InvalidArgument("no track loaded".to_string())
        })?;

        let was_paused = self.inner.state.paused();
        self.start_track(track, position_ms).await.map_err(PlaybackError::from)?;
        if was_paused {
            self.inner.state.set_paused(true);
            self.inner.sink.set_paused(true);
        }
        let _ = self.inner.events.send(PlaybackEvent::Position(position_ms));
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> PlaybackResult<()> {
        if !(0.0..=1.0).contains(&volume) || volume.is_nan() {
            return Err(PlaybackError::InvalidArgument(format!(
                "volume must be in 0.0..=1.0, got {volume}"
            )));
        }
        self.inner.state.set_volume(volume);
        self.inner.sink.set_volume(volume);
        Ok(())
    }

    fn events(&self) -> broadcast::Receiver<PlaybackEvent> {
        self.inner.events.subscribe()
    }

    async fn prefetch(&self, track: TrackRef) {
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let mut events = inner.events.subscribe();
        let handle = tokio::spawn(async move {
            // Wait until the active track has finished resolving, licensing,
            // and started playing audio before prefetching the next track.
            // This prevents `ApplePlaybackContext` from being overwritten while
            // the active track is still exchanging its Widevine license, and
            // avoids competing for bandwidth during startup.
            let _ = tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    match events.recv().await {
                        Ok(PlaybackEvent::Playing) => break,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                }
            })
            .await;

            if inner.shutting_down.load(Ordering::SeqCst) {
                return;
            }

            let media = {
                let existing = inner
                    .resolved
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(&track)
                    .cloned();
                match existing {
                    Some(media) => media,
                    None => match inner.resolver.resolve(&track).await {
                        Ok(media) => {
                            let mut map = inner
                                .resolved
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            if map.len() >= 16 {
                                map.clear();
                            }
                            map.insert(track.clone(), media.clone());
                            media
                        }
                        Err(err) => {
                            debug!(track_id = %track.track_id, %err, "prefetch resolve skipped");
                            return;
                        }
                    },
                }
            };

            match media {
                crate::source::MediaSource::Hls(url) => {
                    let Ok((_, playlist)) = inner.fetcher.load_media_playlist(&url).await else {
                        return;
                    };
                    if let Some(first) = playlist.segments.first()
                        && let Ok(cipher) = inner.fetcher.cipher_for(&first.keys).await
                    {
                        if let Some(init) = &first.init
                            && inner
                                .fetcher
                                .decrypted_bytes(&init.uri, init.byte_range)
                                .is_none()
                            && let Ok(raw) = inner.fetcher.bytes(&init.uri, init.byte_range).await
                        {
                            let processed = if cipher.decrypts_init() {
                                cipher
                                    .decrypt_init(&raw)
                                    .ok()
                                    .map(bytes::Bytes::from)
                            } else {
                                Some(raw)
                            };
                            if let Some(processed) = processed {
                                inner.fetcher.insert_decrypted_bytes(
                                    &init.uri,
                                    init.byte_range,
                                    processed,
                                );
                            }
                        }
                        if inner
                            .fetcher
                            .decrypted_bytes(&first.uri, first.byte_range)
                            .is_none()
                            && let Ok(raw) =
                                inner.fetcher.bytes(&first.uri, first.byte_range).await
                        {
                            let ctx = crate::cipher::SegmentContext {
                                sequence: first.sequence,
                                iv: first.playable_key().and_then(|k| k.iv),
                            };
                            if let Ok(plain) = cipher.decrypt(&ctx, &raw) {
                                inner.fetcher.insert_decrypted_bytes(
                                    &first.uri,
                                    first.byte_range,
                                    bytes::Bytes::from(plain),
                                );
                            }
                        }
                    }
                    if let Some(second) = playlist.segments.get(1) {
                        let _ = inner.fetcher.bytes(&second.uri, second.byte_range).await;
                    }
                    debug!(track_id = %track.track_id, "prefetched & pre-decrypted next HLS track");
                }
                crate::source::MediaSource::Container(url) => {
                    if matches!(url.scheme(), "http" | "https") {
                        let _ = inner.fetcher.bytes(&url, None).await;
                        debug!(track_id = %track.track_id, "prefetched next container track");
                    }
                }
            }
        });

        // Abort any older superseded prefetch task so rapid skips never pile up.
        if let Some(prev) = self
            .inner
            .prefetch_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .replace(handle)
        {
            prev.abort();
        }
    }

    async fn shutdown(&self) -> PlaybackResult<()> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        self.inner.stop_active().await;
        self.inner.sink.flush();
        self.inner.sink.close();
        *self
            .inner
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        info!("native playback backend shut down");
        Ok(())
    }
}

/// Convenience constructor for a backend that plays local files by track id.
///
/// ```no_run
/// # use am_backend_native::local_file_backend;
/// let backend = local_file_backend([("1440833098", "/music/song.m4a")]).unwrap();
/// ```
pub fn local_file_backend<I, S>(files: I) -> Result<NativeBackend>
where
    I: IntoIterator<Item = (S, S)>,
    S: AsRef<str>,
{
    let mut resolver = crate::source::StaticResolver::new();
    for (track_id, path) in files {
        let url = url::Url::from_file_path(path.as_ref()).map_err(|_| NativeError::Url {
            value: path.as_ref().to_string(),
            reason: "not an absolute path".to_string(),
        })?;
        resolver.insert(track_id.as_ref(), MediaSource::from_parsed(url));
    }

    Ok(NativeBackend::builder().resolver(resolver).build())
}
