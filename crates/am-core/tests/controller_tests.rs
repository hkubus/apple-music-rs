//! Integration tests for [`am_core::PlaybackController`] driven by [`MockBackend`].

use am_backend_mock::MockBackend;
use am_core::controller::PlaybackController;
use am_core::events::{AppEvent, EventBus};
use am_core::queue::{PlaybackStatus, QueueItem, RepeatMode};
use am_playback::{PlaybackBackend, PlaybackEvent, TrackRef};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

const TIMEOUT: Duration = Duration::from_secs(2);

struct Harness {
    backend: Arc<MockBackend>,
    controller: PlaybackController,
    bus: EventBus,
}

fn track(id: &str) -> QueueItem {
    QueueItem::new(
        TrackRef::catalog(id, "us"),
        format!("track {id}"),
        "artist",
        "album",
        Some(180_000),
    )
}

fn harness() -> Harness {
    let backend = Arc::new(MockBackend::new());
    let bus = EventBus::default();
    let as_trait: Arc<dyn PlaybackBackend> = backend.clone();
    let controller = PlaybackController::new(as_trait, bus.clone());
    Harness {
        backend,
        controller,
        bus,
    }
}

/// Poll the snapshot until `expected` is reached (the event loop runs concurrently).
async fn wait_for_status(controller: &PlaybackController, expected: PlaybackStatus) -> PlaybackStatus {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let status = controller.snapshot().await.status;
        if status == expected || tokio::time::Instant::now() >= deadline {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Wait for the next `TrackChanged` event and return its payload.
async fn wait_for_track_change(rx: &mut broadcast::Receiver<AppEvent>) -> Option<QueueItem> {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            match rx.recv().await {
                Ok(AppEvent::TrackChanged(item)) => return item,
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .await
    .expect("timed out waiting for TrackChanged")
}

#[tokio::test]
async fn play_queue_starts_the_selected_track() {
    let h = harness();

    let started = h
        .controller
        .play_queue(vec![track("1"), track("2"), track("3")], 1)
        .await
        .expect("play queue");

    assert_eq!(
        started.as_ref().map(|item| item.track.track_id.as_str()),
        Some("2")
    );
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Playing).await,
        PlaybackStatus::Playing
    );

    let snapshot = h.controller.snapshot().await;
    assert_eq!(
        snapshot
            .current
            .as_ref()
            .map(|item| item.track.track_id.as_str()),
        Some("2")
    );
    assert_eq!(snapshot.current_index, Some(1));
    assert_eq!(snapshot.queue_len, 3);
    assert_eq!(snapshot.up_next.len(), 1);

    let backend = h.backend.state().await;
    assert_eq!(backend.current_track, Some(TrackRef::catalog("2", "us")));
    assert!(backend.is_playing);
}

#[tokio::test]
async fn empty_queue_play_stops_playback() {
    let h = harness();
    let mut rx = h.bus.subscribe();

    let started = h.controller.play_queue(Vec::new(), 0).await.expect("play queue");

    assert!(started.is_none());
    assert!(wait_for_track_change(&mut rx).await.is_none());
    assert_eq!(
        h.controller.snapshot().await.status,
        PlaybackStatus::Stopped
    );
}

#[tokio::test]
async fn pause_resume_and_toggle_update_status_and_backend() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1")], 0)
        .await
        .expect("play queue");

    h.controller.pause().await.expect("pause");
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Paused).await,
        PlaybackStatus::Paused
    );
    assert!(!h.backend.state().await.is_playing);

    h.controller.resume().await.expect("resume");
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Playing).await,
        PlaybackStatus::Playing
    );
    assert!(h.backend.state().await.is_playing);

    h.controller.toggle_play_pause().await.expect("toggle");
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Paused).await,
        PlaybackStatus::Paused
    );

    h.controller.toggle_play_pause().await.expect("toggle");
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Playing).await,
        PlaybackStatus::Playing
    );
}

#[tokio::test]
async fn seek_and_volume_are_forwarded() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1")], 0)
        .await
        .expect("play queue");

    h.controller.seek(42_000).await.expect("seek");
    assert_eq!(h.backend.state().await.position_ms, 42_000);
    assert_eq!(h.controller.snapshot().await.position_ms, 42_000);

    h.controller.set_volume(0.35).await.expect("volume");
    assert!((h.backend.state().await.volume - 0.35).abs() < f32::EPSILON);
    assert!((h.controller.snapshot().await.volume - 0.35).abs() < f32::EPSILON);

    assert!(h.controller.set_volume(1.5).await.is_err());
}

#[tokio::test]
async fn invalid_volume_is_rejected_without_changing_state() {
    let h = harness();
    assert!(h.controller.set_volume(f32::NAN).await.is_err());
    assert!((h.controller.snapshot().await.volume - 1.0).abs() < f32::EPSILON);
}

#[tokio::test]
async fn track_ended_advances_to_the_next_track() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2"), track("3")], 0)
        .await
        .expect("play queue");
    let mut rx = h.bus.subscribe();

    h.backend.simulate_track_ended().await;

    let changed = wait_for_track_change(&mut rx).await.expect("track changed");
    assert_eq!(changed.track.track_id, "2");
    assert_eq!(
        h.backend.state().await.current_track,
        Some(TrackRef::catalog("2", "us"))
    );
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Playing).await,
        PlaybackStatus::Playing
    );
}

#[tokio::test]
async fn repeat_one_replays_the_same_track() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2")], 0)
        .await
        .expect("play queue");
    h.controller.set_repeat(RepeatMode::One).await.expect("repeat");
    let mut rx = h.bus.subscribe();

    h.backend.simulate_track_ended().await;

    let changed = wait_for_track_change(&mut rx).await.expect("track changed");
    assert_eq!(changed.track.track_id, "1");
    assert_eq!(
        h.backend.state().await.current_track,
        Some(TrackRef::catalog("1", "us"))
    );
}

#[tokio::test]
async fn repeat_all_wraps_to_the_first_track() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2")], 1)
        .await
        .expect("play queue");
    h.controller.set_repeat(RepeatMode::All).await.expect("repeat");
    let mut rx = h.bus.subscribe();

    h.backend.simulate_track_ended().await;

    let changed = wait_for_track_change(&mut rx).await.expect("track changed");
    assert_eq!(changed.track.track_id, "1");
    assert_eq!(h.backend.state().await.current_track, Some(TrackRef::catalog("1", "us")));
}

#[tokio::test]
async fn repeat_off_stops_at_the_end_of_the_queue() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2")], 1)
        .await
        .expect("play queue");
    let mut rx = h.bus.subscribe();

    h.backend.simulate_track_ended().await;

    assert!(wait_for_track_change(&mut rx).await.is_none());
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Stopped).await,
        PlaybackStatus::Stopped
    );
    assert_eq!(h.controller.snapshot().await.position_ms, 0);
}

#[tokio::test]
async fn next_and_previous_skip_through_the_queue() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2"), track("3")], 0)
        .await
        .expect("play queue");

    let next = h.controller.next().await.expect("next").expect("a track");
    assert_eq!(next.track.track_id, "2");
    assert_eq!(
        h.backend.state().await.current_track,
        Some(TrackRef::catalog("2", "us"))
    );

    let previous = h
        .controller
        .previous()
        .await
        .expect("previous")
        .expect("a track");
    assert_eq!(previous.track.track_id, "1");
    assert_eq!(
        h.backend.state().await.current_track,
        Some(TrackRef::catalog("1", "us"))
    );
}

#[tokio::test]
async fn manual_next_escapes_repeat_one() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2")], 0)
        .await
        .expect("play queue");
    h.controller.set_repeat(RepeatMode::One).await.expect("repeat");

    let next = h.controller.next().await.expect("next").expect("a track");

    assert_eq!(next.track.track_id, "2");
    assert_eq!(h.controller.snapshot().await.repeat, RepeatMode::One);
}

#[tokio::test]
async fn enqueue_next_and_back_update_the_queue() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2")], 0)
        .await
        .expect("play queue");

    let mut rx = h.bus.subscribe();

    h.controller
        .enqueue_next(track("1-next"))
        .await
        .expect("enqueue next");
    assert!(matches!(
        tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("queue changed event")
            .expect("bus open"),
        AppEvent::QueueChanged
    ));

    h.controller
        .enqueue_back(track("1-later"))
        .await
        .expect("enqueue back");

    let snapshot = h.controller.snapshot().await;
    assert_eq!(snapshot.queue_len, 4);
    assert_eq!(
        snapshot
            .up_next
            .iter()
            .map(|item| item.track.track_id.as_str())
            .collect::<Vec<_>>(),
        vec!["1-next", "2", "1-later"]
    );
    assert_eq!(
        snapshot
            .current
            .as_ref()
            .map(|item| item.track.track_id.as_str()),
        Some("1")
    );
}

#[tokio::test]
async fn repeat_and_shuffle_changes_are_published() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1"), track("2"), track("3")], 0)
        .await
        .expect("play queue");

    let mut rx = h.bus.subscribe();
    h.controller.set_repeat(RepeatMode::All).await.expect("repeat");
    assert_eq!(
        tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("repeat event")
            .expect("bus open"),
        AppEvent::RepeatModeChanged(RepeatMode::All)
    );

    h.controller.set_shuffle(true).await.expect("shuffle");
    let mut saw_shuffle = false;
    let mut saw_queue_change = false;
    for _ in 0..2 {
        match tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("shuffle events")
            .expect("bus open")
        {
            AppEvent::ShuffleChanged(enabled) => saw_shuffle = enabled,
            AppEvent::QueueChanged => saw_queue_change = true,
            _ => {}
        }
    }
    assert!(saw_shuffle);
    assert!(saw_queue_change);
    assert!(h.controller.snapshot().await.shuffle);
}

#[tokio::test]
async fn backend_events_are_forwarded_to_the_bus() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1")], 0)
        .await
        .expect("play queue");

    let mut rx = h.bus.subscribe();
    h.controller.seek(1_000).await.expect("seek");

    let mut saw_position = false;
    for _ in 0..8 {
        let event = tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("playback event")
            .expect("bus open");
        if matches!(event, AppEvent::Playback(PlaybackEvent::Position(1_000))) {
            saw_position = true;
            break;
        }
    }
    assert!(saw_position);

    h.backend.simulate_error("stream failed");
    let mut saw_error = false;
    for _ in 0..8 {
        let event = tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("error event")
            .expect("bus open");
        if let AppEvent::Error(message) = event {
            saw_error = message.contains("stream failed");
            break;
        }
    }
    assert!(saw_error);
}

#[tokio::test]
async fn shutdown_releases_the_backend() {
    let h = harness();
    h.controller
        .play_queue(vec![track("1")], 0)
        .await
        .expect("play queue");

    h.controller.shutdown().await.expect("shutdown");

    assert!(h.backend.state().await.is_shutdown);
    assert_eq!(
        h.controller.snapshot().await.status,
        PlaybackStatus::Stopped
    );
    assert!(h.controller.pause().await.is_err());
    assert!(h.controller.play_current().await.is_err());
}

#[tokio::test]
async fn set_queue_seeds_the_queue_without_starting_playback() {
    let h = harness();
    let mut rx = h.controller.events();

    let selected = h
        .controller
        .set_queue(vec![track("1"), track("2"), track("3")], Some(0))
        .await
        .expect("set queue");

    assert_eq!(
        selected.as_ref().map(|item| item.track.track_id.as_str()),
        Some("1")
    );

    let mut saw_queue_changed = false;
    let mut saw_track_changed: Option<Option<QueueItem>> = None;
    for _ in 0..2 {
        match tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("queue events")
            .expect("bus open")
        {
            AppEvent::QueueChanged => saw_queue_changed = true,
            AppEvent::TrackChanged(item) => saw_track_changed = Some(item),
            _ => {}
        }
    }
    assert!(saw_queue_changed);
    assert_eq!(
        saw_track_changed
            .flatten()
            .map(|item| item.track.track_id.clone()),
        Some("1".to_string())
    );

    let snapshot = h.controller.snapshot().await;
    assert_eq!(snapshot.status, PlaybackStatus::Stopped);
    assert_eq!(snapshot.queue_len, 3);
    assert_eq!(snapshot.current_index, Some(0));
    assert_eq!(snapshot.position_ms, 0);

    let backend = h.backend.state().await;
    assert_eq!(backend.current_track, None);
    assert!(!backend.is_playing);

    // The seeded queue still plays on demand.
    h.controller
        .play_current()
        .await
        .expect("play current")
        .expect("a track");
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Playing).await,
        PlaybackStatus::Playing
    );
    assert_eq!(
        h.backend.state().await.current_track,
        Some(TrackRef::catalog("1", "us"))
    );
}

#[tokio::test]
async fn jump_to_switches_the_active_track_and_plays_it() {
    let h = harness();
    h.controller
        .set_queue(vec![track("1"), track("2"), track("3")], Some(0))
        .await
        .expect("set queue");

    let mut rx = h.controller.events();

    let jumped = h
        .controller
        .jump_to(2)
        .await
        .expect("jump")
        .expect("a track");

    assert_eq!(jumped.track.track_id, "3");
    assert_eq!(
        wait_for_status(&h.controller, PlaybackStatus::Playing).await,
        PlaybackStatus::Playing
    );

    let mut saw_queue_changed = false;
    for _ in 0..4 {
        let event = tokio::time::timeout(TIMEOUT, rx.recv())
            .await
            .expect("jump events")
            .expect("bus open");
        if event == AppEvent::QueueChanged {
            saw_queue_changed = true;
            break;
        }
    }
    assert!(saw_queue_changed);

    let snapshot = h.controller.snapshot().await;
    assert_eq!(snapshot.current_index, Some(2));
    assert_eq!(
        snapshot
            .current
            .as_ref()
            .map(|item| item.track.track_id.as_str()),
        Some("3")
    );

    let backend = h.backend.state().await;
    assert_eq!(backend.current_track, Some(TrackRef::catalog("3", "us")));
    assert!(backend.is_playing);
}
