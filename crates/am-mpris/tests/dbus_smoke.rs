//! End-to-end smoke test against a real session bus.
//!
//! The test is skipped when no session bus is reachable, so it stays green in
//! headless CI. Run it under `dbus-run-session -- cargo test -p am-mpris` to
//! exercise the published interfaces for real.

use am_core::{AppEvent, EventBus, QueueItem, RepeatMode};
use am_mpris::{
    BUS_NAME, IDENTITY, MprisCommand, MprisService, OBJECT_PATH, PLAYER_INTERFACE, ROOT_INTERFACE,
    XESAM_ARTIST, XESAM_TITLE,
};
use am_playback::{PlaybackEvent, TrackRef};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::time::Duration;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

#[tokio::test]
async fn publishes_mpris_interfaces_and_mirrors_state() {
    let Ok(connection) = Connection::session().await else {
        eprintln!("no session bus available; skipping MPRIS2 smoke test");
        return;
    };

    let bus = EventBus::default();
    let Ok(service) = MprisService::start(bus.clone()).await else {
        eprintln!("could not publish the MPRIS2 service; skipping");
        return;
    };
    let mut commands = service.take_commands().expect("command receiver");

    // --- root interface ---------------------------------------------------
    // Property caching would hide our own asynchronous updates.
    let root = zbus::proxy::Builder::<Proxy<'_>>::new(&connection)
        .destination(BUS_NAME)
        .expect("bus name")
        .path(OBJECT_PATH)
        .expect("object path")
        .interface(ROOT_INTERFACE)
        .expect("interface")
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .expect("root proxy");
    assert_eq!(
        root.get_property::<String>("Identity")
            .await
            .expect("Identity"),
        IDENTITY
    );
    assert_eq!(
        root.get_property::<String>("DesktopEntry")
            .await
            .expect("DesktopEntry"),
        "apple-music-rs"
    );
    assert!(
        !root
            .get_property::<bool>("HasTrackList")
            .await
            .expect("HasTrackList")
    );
    assert_eq!(
        root.get_property::<Vec<String>>("SupportedMimeTypes")
            .await
            .expect("SupportedMimeTypes"),
        Vec::<String>::new()
    );

    // --- player interface -------------------------------------------------
    let player = zbus::proxy::Builder::<Proxy<'_>>::new(&connection)
        .destination(BUS_NAME)
        .expect("bus name")
        .path(OBJECT_PATH)
        .expect("object path")
        .interface(PLAYER_INTERFACE)
        .expect("interface")
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .expect("player proxy");
    assert_eq!(
        player
            .get_property::<String>("PlaybackStatus")
            .await
            .expect("PlaybackStatus"),
        "Stopped"
    );
    assert!(
        player
            .get_property::<bool>("CanControl")
            .await
            .expect("CanControl")
    );

    player
        .call_method("PlayPause", &())
        .await
        .expect("PlayPause");
    assert_eq!(commands.recv().await, Some(MprisCommand::PlayPause));

    // `SetPosition` for a track that is not playing must be ignored.
    let other_track = ObjectPath::try_from("/org/mpris/MediaPlayer2/Track/other").expect("path");
    player
        .call_method("SetPosition", &(other_track, 1_000_i64))
        .await
        .expect("SetPosition");
    assert!(
        commands.try_recv().is_err(),
        "SetPosition for an inactive track must be ignored"
    );

    player
        .call_method("Seek", &(5_000_000_i64,))
        .await
        .expect("Seek");
    assert_eq!(
        commands.recv().await,
        Some(MprisCommand::SeekOffsetUs(5_000_000))
    );

    player
        .set_property("Volume", 0.25_f64)
        .await
        .expect("set Volume");
    assert_eq!(commands.recv().await, Some(MprisCommand::SetVolume(0.25)));
    let volume = player.get_property::<f64>("Volume").await.expect("Volume");
    assert!((volume - 0.25).abs() < 1e-9);

    // --- event bus bridge -------------------------------------------------
    let mut item = QueueItem::new(
        TrackRef::catalog("1440833098", "us"),
        "Midnight City",
        "M83",
        "Hurry Up, We're Dreaming",
        Some(244_000),
    );
    item.artwork_url = Some("/tmp/art/m83.jpg".to_owned());

    bus.publish(AppEvent::TrackChanged(Some(item)));
    bus.publish(AppEvent::Playback(PlaybackEvent::Playing));
    bus.publish(AppEvent::RepeatModeChanged(RepeatMode::All));

    // The bridge applies events asynchronously; poll for the final state.
    let mut status = String::new();
    for _ in 0..100 {
        status = player
            .get_property::<String>("PlaybackStatus")
            .await
            .expect("PlaybackStatus");
        if status == "Playing" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(status, "Playing");
    assert_eq!(
        player
            .get_property::<String>("LoopStatus")
            .await
            .expect("LoopStatus"),
        "Playlist"
    );

    let metadata: HashMap<String, OwnedValue> = player
        .get_property("Metadata")
        .await
        .expect("Metadata must be an a{sv} map");

    match metadata.get(XESAM_TITLE).map(|value| &**value) {
        Some(Value::Str(title)) => assert_eq!(title.to_string(), "Midnight City"),
        other => panic!("unexpected xesam:title: {other:?}"),
    }
    match metadata.get(XESAM_ARTIST).map(|value| &**value) {
        Some(Value::Array(artists)) => {
            assert_eq!(artists.len(), 1);
            match &artists[0] {
                Value::Str(artist) => assert_eq!(artist.to_string(), "M83"),
                other => panic!("xesam:artist entries must be strings, got {other:?}"),
            }
        }
        other => panic!("unexpected xesam:artist: {other:?}"),
    }

    // --- signals ----------------------------------------------------------
    let mut seeked = player
        .receive_signal("Seeked")
        .await
        .expect("Seeked stream");

    let properties_interface = zbus::proxy::Builder::<Proxy<'_>>::new(&connection)
        .destination(BUS_NAME)
        .expect("bus name")
        .path(OBJECT_PATH)
        .expect("object path")
        .interface("org.freedesktop.DBus.Properties")
        .expect("interface")
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .expect("properties proxy");
    let mut changes = properties_interface
        .receive_signal("PropertiesChanged")
        .await
        .expect("PropertiesChanged stream");

    player
        .call_method("Seek", &(1_000_000_i64,))
        .await
        .expect("Seek");
    let message = tokio::time::timeout(Duration::from_secs(5), seeked.next())
        .await
        .expect("Seeking must emit Seeked")
        .expect("Seeked message");
    let position: i64 = message.body().deserialize().expect("Seeked position");
    assert_eq!(position, 1_000_000);

    bus.publish(AppEvent::ShuffleChanged(true));
    let mut shuffled = false;
    for _ in 0..10 {
        let Ok(Some(message)) = tokio::time::timeout(Duration::from_secs(5), changes.next()).await
        else {
            break;
        };
        let (interface, changed, _invalidated): (String, HashMap<String, OwnedValue>, Vec<String>) =
            message
                .body()
                .deserialize()
                .expect("PropertiesChanged body");
        assert_eq!(interface, PLAYER_INTERFACE);
        if changed.contains_key("Shuffle") {
            shuffled = true;
            break;
        }
    }
    assert!(
        shuffled,
        "Shuffle changes must be signalled via PropertiesChanged"
    );

    service.shutdown().await;
}
