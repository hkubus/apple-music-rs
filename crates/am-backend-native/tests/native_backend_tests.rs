//! End-to-end tests for [`NativeBackend`].
//!
//! These drive the real `PlaybackBackend` implementation: playlist parsing,
//! segment fetching, demux, AAC decode, and event emission. The audio device is
//! replaced by a recording sink, so the tests run on machines without a sound
//! card while still covering the full pipeline.

use am_backend_native::{
    AudioSink, MediaSource, NativeBackend, RecordingSink, StaticResolver, hls::Playlist,
    source::StreamResolver,
};
use am_playback::{PlaybackBackend, PlaybackEvent, TrackRef};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use url::Url;

const TRACK: &str = "1440833098";

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hls")
        .join(name)
}

fn fixture_url(name: &str) -> Url {
    Url::from_file_path(fixture(name)).expect("fixture path is absolute")
}

/// Backend wired to a fixture with a recording sink.
fn backend_for(source: MediaSource) -> (NativeBackend, Arc<RecordingSink>) {
    let mut resolver = StaticResolver::new();
    resolver.insert(TRACK, source);

    let sink = Arc::new(RecordingSink::new(8_192));
    let backend = NativeBackend::builder()
        .resolver(resolver)
        .shared_sink(sink.clone())
        .build();

    (backend, sink)
}

fn hls_backend() -> (NativeBackend, Arc<RecordingSink>) {
    backend_for(MediaSource::Hls(fixture_url("index.m3u8")))
}

/// Wait for the next `TrackEnded`, collecting everything in between.
async fn drain_to_end(
    events: &mut broadcast::Receiver<PlaybackEvent>,
) -> Vec<PlaybackEvent> {
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, events.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for TrackEnded; saw {seen:?}"))
            .expect("event channel stays open");
        seen.push(event.clone());
        if matches!(event, PlaybackEvent::TrackEnded | PlaybackEvent::Error(_)) {
            return seen;
        }
    }
}

/// Estimate a frequency from upward zero crossings of mono PCM.
///
/// A Schmitt trigger at a fraction of the peak discards crossings caused by
/// codec noise around zero, which otherwise inflate the count.
fn estimate_hz(samples: &[f32], sample_rate: u32) -> f64 {
    let peak = samples.iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
    let threshold = peak * 0.25;
    let mut armed = false;
    let mut crossings = 0usize;

    for sample in samples {
        if *sample < -threshold {
            armed = true;
        } else if armed && *sample > threshold {
            armed = false;
            crossings += 1;
        }
    }

    crossings as f64 * sample_rate as f64 / samples.len() as f64
}

#[tokio::test]
async fn plays_hls_track_to_completion() {
    let (backend, sink) = hls_backend();
    let mut events = backend.events();

    backend
        .play(TrackRef::catalog(TRACK, "us"))
        .await
        .expect("HLS fixture resolves and starts");

    let seen = drain_to_end(&mut events).await;
    assert!(
        !seen.iter().any(|event| matches!(event, PlaybackEvent::Error(_))),
        "playback reported an error: {seen:?}"
    );
    assert!(
        seen.iter().any(|event| matches!(event, PlaybackEvent::Playing)),
        "expected a Playing event in {seen:?}"
    );

    let format = sink.format().expect("device format was configured");
    assert_eq!(format.sample_rate, 44_100);
    assert_eq!(format.channels, 1);

    // The fixture is two seconds of a 440 Hz tone.
    let seconds = sink.delivered_frames() as f64 / f64::from(format.sample_rate);
    assert!(
        (1.5..=2.5).contains(&seconds),
        "expected about two seconds of audio, delivered {seconds:.2}s"
    );

    let peak = sink
        .captured()
        .iter()
        .fold(0.0f32, |acc, sample| acc.max(sample.abs()));
    assert!(peak > 0.1, "decoded audio is silent (peak {peak})");

    let hz = estimate_hz(&sink.captured(), format.sample_rate);
    assert!(
        (370.0..=510.0).contains(&hz),
        "expected a ~440 Hz tone, estimated {hz:.0} Hz"
    );

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn plays_container_track_to_completion() {
    // The fixture file is a self-contained fragmented MP4 (init + fragments).
    let (backend, sink) = backend_for(MediaSource::Container(fixture_url("media.mp4")));
    let mut events = backend.events();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();

    let seen = drain_to_end(&mut events).await;
    assert!(
        !seen.iter().any(|event| matches!(event, PlaybackEvent::Error(_))),
        "container playback reported an error: {seen:?}"
    );

    let format = sink.format().expect("device format was configured");
    let seconds = sink.delivered_frames() as f64 / f64::from(format.sample_rate);
    assert!(
        (1.5..=2.5).contains(&seconds),
        "expected about two seconds of audio, delivered {seconds:.2}s"
    );

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn reports_position_while_playing() {
    let (backend, _sink) = hls_backend();
    let mut events = backend.events();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();

    let seen = drain_to_end(&mut events).await;
    let positions: Vec<u64> = seen
        .iter()
        .filter_map(|event| match event {
            PlaybackEvent::Position(position) => Some(*position),
            _ => None,
        })
        .collect();

    assert!(!positions.is_empty(), "expected position updates, saw {seen:?}");
    assert!(
        positions.windows(2).all(|pair| pair[0] <= pair[1]),
        "positions must not go backwards: {positions:?}"
    );

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn pauses_and_resumes() {
    let (backend, sink) = hls_backend();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();
    backend
        .pause()
        .await
        .expect("pause is accepted while playing");
    assert!(sink.is_paused());

    backend.resume().await.expect("resume is accepted after pause");
    assert!(!sink.is_paused());

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn seeking_restarts_and_reaches_the_end_again() {
    let (backend, sink) = hls_backend();
    let mut events = backend.events();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();
    drain_to_end(&mut events).await;

    let before = sink.delivered_frames();
    backend.seek(1_000).await.expect("seek is accepted");

    let seen = drain_to_end(&mut events).await;
    assert!(
        !seen.iter().any(|event| matches!(event, PlaybackEvent::Error(_))),
        "seek produced an error: {seen:?}"
    );

    let format = sink.format().unwrap();
    let seconds = sink.delivered_frames() as f64 / f64::from(format.sample_rate);
    assert!(
        before > 0 && seconds > 0.0,
        "playback resumes after seeking (before {before} frames, after {seconds:.2}s)"
    );

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn volume_is_validated_and_applied() {
    let (backend, sink) = hls_backend();

    backend.set_volume(0.5).await.unwrap();
    assert!((sink.volume() - 0.5).abs() < f32::EPSILON);

    assert!(backend.set_volume(1.5).await.is_err());
    assert!(backend.set_volume(-0.1).await.is_err());
    assert!(backend.set_volume(f32::NAN).await.is_err());

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn unresolved_track_fails_loudly() {
    let (backend, _sink) = hls_backend();

    let err = backend
        .play(TrackRef::catalog("not-registered", "us"))
        .await
        .expect_err("an unresolvable track must fail");

    assert!(
        err.to_string().contains("not-registered"),
        "error names the track: {err}"
    );

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn unsupported_codec_is_reported_as_an_event() {
    // A file that is not audio at all.
    let path = std::env::temp_dir().join(format!("am-native-not-audio-{}", std::process::id()));
    std::fs::write(&path, vec![0x42u8; 4096]).unwrap();
    let url = Url::from_file_path(&path).unwrap();

    let (backend, _sink) = backend_for(MediaSource::Container(url));
    let mut events = backend.events();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();

    let seen = drain_to_end(&mut events).await;
    assert!(
        seen.iter().any(|event| matches!(event, PlaybackEvent::Error(_))),
        "garbage input must surface an Error event: {seen:?}"
    );

    backend.shutdown().await.unwrap();
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn drm_protected_stream_fails_before_fetching_segments() {
    let (backend, sink) = backend_for(MediaSource::Hls(fixture_url("drm.m3u8")));
    let mut events = backend.events();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();

    let seen = drain_to_end(&mut events).await;
    let error = seen
        .iter()
        .find_map(|event| match event {
            PlaybackEvent::Error(message) => Some(message.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a FairPlay stream must fail loudly, saw {seen:?}"));

    assert!(
        error.contains("FairPlay"),
        "the error names the DRM system: {error}"
    );
    assert!(
        error.contains("content decryption module"),
        "the error explains what is missing: {error}"
    );
    assert_eq!(
        sink.delivered_frames(),
        0,
        "no undecrypted ciphertext may reach the audio device"
    );

    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn shutdown_stops_the_backend() {
    let (backend, sink) = hls_backend();

    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();
    backend.shutdown().await.unwrap();

    assert!(backend.pause().await.is_err(), "a shut down backend rejects commands");
    assert_eq!(sink.buffered_frames(), 0, "shutdown drops buffered audio");
}

#[tokio::test]
async fn resolver_can_be_shared_dyn() {
    let mut resolver = StaticResolver::new();
    resolver.insert(TRACK, MediaSource::Hls(fixture_url("index.m3u8")));
    let resolver: Arc<dyn StreamResolver> = Arc::new(resolver);

    let backend = NativeBackend::builder()
        .shared_resolver(resolver)
        .recording_sink()
        .build();

    let mut events = backend.events();
    backend.play(TrackRef::catalog(TRACK, "us")).await.unwrap();
    let seen = drain_to_end(&mut events).await;
    assert!(!seen.is_empty());

    backend.shutdown().await.unwrap();
}

#[test]
fn fixture_playlist_matches_the_parser() {
    let text = std::fs::read_to_string(fixture("index.m3u8")).unwrap();
    let url = Url::parse("https://fixture.test/index.m3u8").unwrap();
    let Playlist::Media(media) = Playlist::parse(&text, &url).unwrap() else {
        panic!("fixture is a media playlist");
    };

    assert_eq!(media.segments.len(), 5);
    assert_eq!(media.total_duration_ms, 2_044);
    assert!(media.segments[0].init.is_some());
}
