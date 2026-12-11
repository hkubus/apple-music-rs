//! Headless unit tests: no session bus or D-Bus daemon is required.

use crate::command::{CommandReceiver, MprisCommand, command_channel};
use crate::metadata::{
    MPRIS_ART_URL, MPRIS_LENGTH, MPRIS_TRACK_ID, NO_TRACK_PATH, TRACK_PATH_PREFIX, TrackMetadata,
    XESAM_ALBUM, XESAM_ARTIST, XESAM_TITLE, artwork_uri, track_object_path,
};
use crate::service::{
    BUS_NAME, DESKTOP_ENTRY, IDENTITY, MprisShared, OBJECT_PATH, PLAYER_INTERFACE, PlayerInterface,
    ROOT_INTERFACE, RootInterface,
};
use crate::shutdown::ShutdownSignal;
use crate::state::{LoopStatus, MprisState, playback_status_str};
use am_core::{AppEvent, EventBus, PlaybackStatus, QueueItem, RepeatMode};
use am_playback::{PlaybackEvent, TrackRef};
use std::collections::HashMap;
use std::sync::Arc;
use zbus::zvariant::Value;

// --- helpers ---------------------------------------------------------------

fn queue_item() -> QueueItem {
    let mut item = QueueItem::new(
        TrackRef::catalog("1440833098", "us"),
        "Midnight City",
        "M83",
        "Hurry Up, We're Dreaming",
        Some(244_000),
    );
    item.artwork_url =
        Some("https://is1-ssl.mzstatic.com/image/thumb/abc/600x600bb.jpg".to_owned());
    item
}

fn shared() -> (Arc<MprisShared>, CommandReceiver) {
    let (tx, rx) = command_channel();
    (MprisShared::new(tx), rx)
}

fn drain(rx: &mut CommandReceiver) -> Vec<MprisCommand> {
    let mut commands = Vec::new();
    while let Ok(command) = rx.try_recv() {
        commands.push(command);
    }
    commands
}

fn str_of(map: &HashMap<String, Value<'static>>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(Value::Str(value)) => Some(value.to_string()),
        _ => None,
    }
}

fn u64_of(map: &HashMap<String, Value<'static>>, key: &str) -> Option<i64> {
    match map.get(key) {
        Some(Value::I64(value)) => Some(*value),
        Some(Value::U64(value)) => Some(*value as i64),
        _ => None,
    }
}

fn path_of(map: &HashMap<String, Value<'static>>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(Value::ObjectPath(value)) => Some(value.to_string()),
        _ => None,
    }
}

fn strings_of(map: &HashMap<String, Value<'static>>, key: &str) -> Option<Vec<String>> {
    match map.get(key) {
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| match value {
                Value::Str(value) => Some(value.to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

// --- metadata --------------------------------------------------------------

#[test]
fn metadata_maps_track_id_to_a_valid_object_path() {
    let metadata = TrackMetadata::from_queue_item(&queue_item());
    let map = metadata.to_value_map();

    let track_id = path_of(&map, MPRIS_TRACK_ID).expect("mpris:trackid must be an object path");
    assert_eq!(track_id, "/org/mpris/MediaPlayer2/Track/id_1440833098");
    assert!(track_id.starts_with(TRACK_PATH_PREFIX));
    assert!(zbus::zvariant::ObjectPath::try_from(track_id.as_str()).is_ok());
}

#[test]
fn metadata_converts_length_from_milliseconds_to_microseconds() {
    let mut item = queue_item();
    item.duration_ms = Some(3_600_000);
    let map = TrackMetadata::from_queue_item(&item).to_value_map();

    assert_eq!(u64_of(&map, MPRIS_LENGTH), Some(3_600_000_000));
}

#[test]
fn metadata_omits_length_when_unknown() {
    let mut item = queue_item();
    item.duration_ms = None;
    let map = TrackMetadata::from_queue_item(&item).to_value_map();

    assert!(!map.contains_key(MPRIS_LENGTH));
}

#[test]
fn metadata_keeps_remote_artwork_and_formats_cached_paths() {
    let item = queue_item();
    let map = TrackMetadata::from_queue_item(&item).to_value_map();
    assert_eq!(
        str_of(&map, MPRIS_ART_URL).as_deref(),
        Some("https://is1-ssl.mzstatic.com/image/thumb/abc/600x600bb.jpg")
    );

    let mut cached = queue_item();
    cached.artwork_url = Some("/home/user/.cache/apple-music-rs/art/abc.jpg".to_owned());
    let map = TrackMetadata::from_queue_item(&cached).to_value_map();
    assert_eq!(
        str_of(&map, MPRIS_ART_URL).as_deref(),
        Some("file:///home/user/.cache/apple-music-rs/art/abc.jpg")
    );
}

#[test]
fn metadata_includes_xesam_fields() {
    let map = TrackMetadata::from_queue_item(&queue_item()).to_value_map();

    assert_eq!(str_of(&map, XESAM_TITLE).as_deref(), Some("Midnight City"));
    assert_eq!(
        str_of(&map, XESAM_ALBUM).as_deref(),
        Some("Hurry Up, We're Dreaming")
    );
    assert_eq!(
        strings_of(&map, XESAM_ARTIST),
        Some(vec!["M83".to_owned()]),
        "xesam:artist must be an array of strings"
    );
}

#[test]
fn metadata_for_no_track_uses_the_no_track_path() {
    let map = TrackMetadata::default().to_value_map();

    assert_eq!(
        path_of(&map, MPRIS_TRACK_ID).as_deref(),
        Some(NO_TRACK_PATH)
    );
    assert!(!map.contains_key(XESAM_TITLE));
}

#[test]
fn artwork_uri_handles_urls_and_local_paths() {
    assert_eq!(
        artwork_uri("https://example.com/a.jpg").as_deref(),
        Some("https://example.com/a.jpg")
    );
    assert_eq!(
        artwork_uri("file:///tmp/a.jpg").as_deref(),
        Some("file:///tmp/a.jpg")
    );
    assert_eq!(
        artwork_uri("/tmp/a b.jpg").as_deref(),
        Some("file:///tmp/a%20b.jpg")
    );
    assert_eq!(artwork_uri("relative/a.jpg"), None);
    assert_eq!(artwork_uri("   "), None);
}

#[test]
fn track_object_path_sanitizes_identifiers() {
    assert_eq!(
        track_object_path("abc").as_str(),
        "/org/mpris/MediaPlayer2/Track/abc"
    );
    assert_eq!(
        track_object_path("i.1234/56").as_str(),
        "/org/mpris/MediaPlayer2/Track/i_1234_56"
    );
    assert_eq!(track_object_path(""), NO_TRACK_PATH);
    assert_eq!(
        track_object_path("1234").as_str(),
        "/org/mpris/MediaPlayer2/Track/id_1234"
    );
}

// --- state -----------------------------------------------------------------

#[test]
fn loop_status_round_trips_with_repeat_mode() {
    for (mode, status) in [
        (RepeatMode::Off, LoopStatus::None),
        (RepeatMode::One, LoopStatus::Track),
        (RepeatMode::All, LoopStatus::Playlist),
    ] {
        assert_eq!(LoopStatus::from(mode), status);
        assert_eq!(RepeatMode::from(status), mode);
        assert_eq!(status.as_str().parse::<LoopStatus>(), Ok(status));
    }

    assert_eq!(LoopStatus::None.as_str(), "None");
    assert_eq!(LoopStatus::Track.as_str(), "Track");
    assert_eq!(LoopStatus::Playlist.as_str(), "Playlist");
    assert!("Bogus".parse::<LoopStatus>().is_err());
}

#[test]
fn playback_status_uses_mpris_wire_values() {
    assert_eq!(playback_status_str(PlaybackStatus::Playing), "Playing");
    assert_eq!(playback_status_str(PlaybackStatus::Paused), "Paused");
    assert_eq!(playback_status_str(PlaybackStatus::Stopped), "Stopped");
    assert_eq!(playback_status_str(PlaybackStatus::Buffering), "Playing");
}

#[test]
fn track_change_updates_metadata_and_resets_position() {
    let mut state = MprisState {
        position_us: 42_000_000,
        ..MprisState::default()
    };

    let delta = state.apply(&AppEvent::TrackChanged(Some(queue_item())));

    assert!(delta.metadata);
    assert!(delta.seeked);
    assert_eq!(state.position_us, 0);
    assert_eq!(state.metadata.title.as_deref(), Some("Midnight City"));
}

#[test]
fn clearing_the_track_stops_playback() {
    let mut state = MprisState {
        status: PlaybackStatus::Playing,
        ..MprisState::default()
    };

    let delta = state.apply(&AppEvent::TrackChanged(None));

    assert_eq!(state.status, PlaybackStatus::Stopped);
    assert!(delta.playback_status);
    assert!(delta.metadata);
}

#[test]
fn playback_events_drive_properties() {
    let mut state = MprisState::default();

    let delta = state.apply(&AppEvent::Playback(PlaybackEvent::Playing));
    assert!(delta.playback_status);
    assert_eq!(state.status, PlaybackStatus::Playing);

    let delta = state.apply(&AppEvent::Playback(PlaybackEvent::Paused));
    assert!(delta.playback_status);
    assert_eq!(state.status, PlaybackStatus::Paused);

    let _ended = state.apply(&AppEvent::Playback(PlaybackEvent::TrackEnded));
    assert_eq!(state.status, PlaybackStatus::Stopped);
    assert_eq!(state.position_us, 0);

    // Repeated identical events must not spam the bus.
    assert!(
        state
            .apply(&AppEvent::Playback(PlaybackEvent::TrackEnded))
            .is_empty()
    );
}

#[test]
fn smooth_position_progress_is_not_a_seek() {
    let mut state = MprisState::default();

    let delta = state.apply(&AppEvent::Playback(PlaybackEvent::Position(250)));
    assert!(!delta.seeked);
    assert_eq!(state.position_us, 250_000);

    let delta = state.apply(&AppEvent::Playback(PlaybackEvent::Position(500)));
    assert!(!delta.seeked);
    assert_eq!(state.position_us, 500_000);
}

#[test]
fn large_position_jump_is_reported_as_a_seek() {
    let mut state = MprisState::default();
    let _progress = state.apply(&AppEvent::Playback(PlaybackEvent::Position(1_000)));

    let delta = state.apply(&AppEvent::Playback(PlaybackEvent::Position(120_000)));

    assert!(delta.seeked);
    assert_eq!(state.position_us, 120_000_000);
}

#[test]
fn volume_repeat_and_shuffle_events_update_state() {
    let mut state = MprisState::default();

    let delta = state.apply(&AppEvent::VolumeChanged(0.4));
    assert!(delta.volume);
    // `VolumeChanged` carries an f32, so compare with a tolerance.
    assert!((state.volume - 0.4).abs() < 1e-6);

    let delta = state.apply(&AppEvent::RepeatModeChanged(RepeatMode::One));
    assert!(delta.loop_status);
    assert_eq!(state.loop_status, LoopStatus::Track);

    let delta = state.apply(&AppEvent::ShuffleChanged(true));
    assert!(delta.shuffle);
    assert!(state.shuffle);

    // No change, no signal.
    assert!(state.apply(&AppEvent::ShuffleChanged(true)).is_empty());
    assert!(
        state
            .apply(&AppEvent::RepeatModeChanged(RepeatMode::One))
            .is_empty()
    );
}

#[test]
fn unrelated_events_are_ignored() {
    let mut state = MprisState::default();

    assert!(state.apply(&AppEvent::QueueChanged).is_empty());
    assert!(state.apply(&AppEvent::LibrarySynced).is_empty());
    assert!(state.apply(&AppEvent::Error("boom".to_owned())).is_empty());
    assert!(
        state
            .apply(&AppEvent::Playback(PlaybackEvent::Error("boom".to_owned())))
            .is_empty()
    );
}

// --- commands --------------------------------------------------------------

#[tokio::test]
async fn transport_methods_emit_commands() {
    let (shared, mut rx) = shared();
    let player = PlayerInterface::new(Arc::clone(&shared));

    player.next().await;
    player.previous().await;
    player.play().await;
    player.pause().await;
    player.play_pause().await;
    player.stop().await;

    assert_eq!(
        drain(&mut rx),
        vec![
            MprisCommand::Next,
            MprisCommand::Previous,
            MprisCommand::Play,
            MprisCommand::Pause,
            MprisCommand::PlayPause,
            MprisCommand::Stop,
        ]
    );
}

#[tokio::test]
async fn root_interface_emits_raise_and_quit() {
    let (shared, mut rx) = shared();
    let root = RootInterface::new(Arc::clone(&shared));

    root.raise().await;
    root.quit().await;

    assert_eq!(
        drain(&mut rx),
        vec![MprisCommand::Raise, MprisCommand::Quit]
    );
}

#[test]
fn seek_offset_moves_position_and_emits_a_command() {
    let (shared, mut rx) = shared();
    shared.apply_event(&AppEvent::TrackChanged(Some(queue_item())));
    shared.apply_event(&AppEvent::Playback(PlaybackEvent::Position(10_000)));

    let position_us = shared.seek_offset(5_000_000);

    assert_eq!(position_us, 15_000_000);
    assert_eq!(shared.position_us(), 15_000_000);
    assert_eq!(drain(&mut rx), vec![MprisCommand::SeekOffsetUs(5_000_000)]);
}

#[test]
fn seek_offset_never_goes_below_zero() {
    let (shared, mut rx) = shared();

    let position_us = shared.seek_offset(-3_000_000);

    assert_eq!(position_us, 0);
    assert_eq!(drain(&mut rx), vec![MprisCommand::SeekOffsetUs(-3_000_000)]);
}

#[test]
fn set_position_accepts_only_the_current_track() {
    let (shared, mut rx) = shared();
    shared.apply_event(&AppEvent::TrackChanged(Some(queue_item())));
    let current = shared.snapshot().metadata.track_path();

    assert_eq!(
        shared.set_position("/org/mpris/MediaPlayer2/Track/other", 1_000),
        None
    );
    assert!(drain(&mut rx).is_empty());

    assert_eq!(shared.set_position(&current, 90_000_000), Some(90_000_000));
    assert_eq!(shared.position_us(), 90_000_000);
    assert_eq!(
        drain(&mut rx),
        vec![MprisCommand::SetPositionUs(90_000_000)]
    );

    // Negative positions are rejected outright.
    assert_eq!(shared.set_position(&current, -1), None);
}

#[test]
fn set_position_is_clamped_to_the_track_length() {
    let (shared, mut rx) = shared();
    shared.apply_event(&AppEvent::TrackChanged(Some(queue_item())));

    let current = shared.snapshot().metadata.track_path();
    assert_eq!(
        shared.set_position(&current, 900_000_000),
        Some(244_000_000)
    );
    assert_eq!(
        drain(&mut rx),
        vec![MprisCommand::SetPositionUs(244_000_000)]
    );
}

#[test]
fn volume_is_clamped_and_emitted() {
    let (shared, mut rx) = shared();

    assert!(shared.set_volume(0.5));
    assert!(
        shared.set_volume(2.0),
        "out of range volume is clamped to 1.0"
    );
    assert!((shared.volume() - 1.0).abs() < f64::EPSILON);
    assert!(!shared.set_volume(1.0), "unchanged volume emits nothing");
    assert!(!shared.set_volume(f64::NAN), "NaN volume is rejected");

    assert_eq!(
        drain(&mut rx),
        vec![MprisCommand::SetVolume(0.5), MprisCommand::SetVolume(1.0)]
    );
}

#[test]
fn loop_status_and_shuffle_emit_commands() {
    let (shared, mut rx) = shared();

    assert!(shared.set_loop_status(LoopStatus::Playlist));
    assert!(!shared.set_loop_status(LoopStatus::Playlist));
    assert!(shared.set_shuffle(true));
    assert!(!shared.set_shuffle(true));

    assert_eq!(
        drain(&mut rx),
        vec![
            MprisCommand::SetLoopStatus(RepeatMode::All),
            MprisCommand::SetShuffle(true),
        ]
    );
}

#[test]
fn commands_are_dropped_when_the_receiver_is_gone() {
    let (shared, rx) = shared();
    drop(rx);

    // Must not panic; the drop is logged.
    shared.play();
    shared.seek_offset(1_000);
}

// --- interfaces ------------------------------------------------------------

#[test]
fn constants_match_the_published_mpris_names() {
    assert_eq!(BUS_NAME, "org.mpris.MediaPlayer2.apple_music_rs");
    assert_eq!(OBJECT_PATH, "/org/mpris/MediaPlayer2");
    assert_eq!(ROOT_INTERFACE, "org.mpris.MediaPlayer2");
    assert_eq!(PLAYER_INTERFACE, "org.mpris.MediaPlayer2.Player");
    assert_eq!(IDENTITY, "Apple Music");
    assert_eq!(DESKTOP_ENTRY, "apple-music-rs");
}

#[test]
fn root_interface_reports_identity_and_capabilities() {
    let (shared, _rx) = shared();
    let root = RootInterface::new(shared);

    assert_eq!(root.identity(), IDENTITY);
    assert_eq!(root.desktop_entry(), DESKTOP_ENTRY);
    assert!(root.can_quit());
    assert!(root.can_raise());
    assert!(!root.has_track_list());
    assert!(root.supported_uri_schemes().is_empty());
    assert!(root.supported_mime_types().is_empty());
}

#[test]
fn player_properties_reflect_shared_state() {
    let (shared, _rx) = shared();
    let player = PlayerInterface::new(Arc::clone(&shared));

    assert_eq!(player.playback_status(), "Stopped");
    assert_eq!(player.loop_status(), "None");
    assert!(!player.shuffle());
    assert_eq!(player.rate(), 1.0);
    assert_eq!(player.minimum_rate(), 1.0);
    assert_eq!(player.maximum_rate(), 1.0);
    assert_eq!(player.position(), 0);
    assert_eq!(player.volume(), 1.0);
    assert!(player.can_control());
    assert!(player.can_play());
    assert!(player.can_pause());
    assert!(player.can_seek());
    assert!(player.can_go_next());
    assert!(player.can_go_previous());

    shared.apply_event(&AppEvent::Playback(PlaybackEvent::Playing));
    shared.apply_event(&AppEvent::RepeatModeChanged(RepeatMode::All));
    shared.apply_event(&AppEvent::ShuffleChanged(true));
    shared.apply_event(&AppEvent::VolumeChanged(0.5));
    shared.apply_event(&AppEvent::TrackChanged(Some(queue_item())));

    assert_eq!(player.playback_status(), "Playing");
    assert_eq!(player.loop_status(), "Playlist");
    assert!(player.shuffle());
    assert!((player.volume() - 0.5).abs() < f64::EPSILON);

    let metadata = player.metadata();
    assert_eq!(
        path_of(&metadata, MPRIS_TRACK_ID).as_deref(),
        Some("/org/mpris/MediaPlayer2/Track/id_1440833098")
    );
    assert_eq!(
        str_of(&metadata, XESAM_TITLE).as_deref(),
        Some("Midnight City")
    );
}

#[test]
fn player_setters_update_state_and_emit_commands() {
    let (shared, mut rx) = shared();
    let player = PlayerInterface::new(Arc::clone(&shared));

    player.set_volume(0.75);
    player.set_shuffle(true);
    player.set_loop_status("Track".to_owned());

    assert!((player.volume() - 0.75).abs() < f64::EPSILON);
    assert!(player.shuffle());
    assert_eq!(player.loop_status(), "Track");
    assert_eq!(
        drain(&mut rx),
        vec![
            MprisCommand::SetVolume(0.75),
            MprisCommand::SetShuffle(true),
            MprisCommand::SetLoopStatus(RepeatMode::One),
        ]
    );

    // Unknown loop status values are ignored, not forwarded.
    player.set_loop_status("Bogus".to_owned());
    assert!(drain(&mut rx).is_empty());
}

// --- event bus wiring ------------------------------------------------------

#[tokio::test]
async fn event_bus_events_feed_the_mpris_state() {
    let bus = EventBus::default();
    let mut events = bus.subscribe();
    let (shared, _rx) = shared();
    let player = PlayerInterface::new(Arc::clone(&shared));

    bus.publish(AppEvent::TrackChanged(Some(queue_item())));
    bus.publish(AppEvent::Playback(PlaybackEvent::Playing));
    bus.publish(AppEvent::VolumeChanged(0.3));
    bus.publish(AppEvent::RepeatModeChanged(RepeatMode::One));
    bus.publish(AppEvent::ShuffleChanged(true));

    for _ in 0..5 {
        let event = events.recv().await.expect("event");
        shared.apply_event(&event);
    }

    assert_eq!(player.playback_status(), "Playing");
    assert_eq!(player.loop_status(), "Track");
    assert!(player.shuffle());
    assert!((player.volume() - 0.3).abs() < 1e-6);
    assert_eq!(
        str_of(&player.metadata(), XESAM_ALBUM).as_deref(),
        Some("Hurry Up, We're Dreaming")
    );
}

#[test]
fn shutdown_signals_map_to_exit_codes() {
    assert_eq!(ShutdownSignal::Interrupt.exit_code(), 130);
    assert_eq!(ShutdownSignal::Terminate.exit_code(), 143);
}
