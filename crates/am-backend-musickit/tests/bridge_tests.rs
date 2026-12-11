//! Integration tests for the loopback bridge and the MusicKit backend transport.
//!
//! These tests exercise the real HTTP + WebSocket server with a mock helper page,
//! so they need no Chromium installation and never touch Apple's CDN.

use am_backend_musickit::{BackendCommand, Bridge, HelperEvent, MusicKitBackend, MusicKitConfig};
use am_playback::{PlaybackBackend, PlaybackEvent, TrackRef};
use futures_util::{SinkExt, StreamExt};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::Utf8Bytes;
use tokio_tungstenite::connect_async;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Read the next text frame, skipping control frames.
async fn next_text<S>(socket: &mut WebSocketStream<S>) -> String
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    loop {
        let message = tokio::time::timeout(CONNECT_TIMEOUT, socket.next())
            .await
            .expect("timed out waiting for a WebSocket frame")
            .expect("WebSocket closed before a frame arrived")
            .expect("WebSocket error");
        match message {
            Message::Text(text) => return text.as_str().to_owned(),
            Message::Close(_) => panic!("WebSocket closed instead of sending text"),
            _ => continue,
        }
    }
}

async fn send_text<S>(socket: &mut WebSocketStream<S>, payload: String)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    socket
        .send(Message::Text(Utf8Bytes::from(payload)))
        .await
        .expect("send text frame");
}

/// Perform a raw HTTP GET and return the full response (status line + body).
async fn http_get(port: u16, target: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("write request");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read response");
    String::from_utf8_lossy(&response).into_owned()
}

/// Derive the helper WebSocket URL from the page URL the backend advertises.
fn ws_url_from_page_url(page_url: &str) -> String {
    let rest = page_url
        .strip_prefix("http://")
        .expect("page url starts with http://");
    let (authority, query) = rest.split_once("/?").expect("page url carries a query");
    format!("ws://{authority}/ws?{query}")
}

#[tokio::test]
async fn page_requires_the_launch_token() {
    let bridge = Bridge::start_with_token(TOKEN).await.expect("start bridge");

    let authorized = http_get(bridge.port(), &format!("/?token={TOKEN}")).await;
    assert!(authorized.starts_with("HTTP/1.1 200 OK"), "got: {authorized}");
    assert!(authorized.contains("js-cdn.music.apple.com/musickit/v3/musickit.js"));

    let denied = http_get(bridge.port(), "/?token=wrong").await;
    assert!(denied.starts_with("HTTP/1.1 401"), "got: {denied}");

    let missing = http_get(bridge.port(), "/").await;
    assert!(missing.starts_with("HTTP/1.1 401"), "got: {missing}");
}

#[tokio::test]
async fn unknown_paths_are_not_found_and_healthz_is_open() {
    let bridge = Bridge::start_with_token(TOKEN).await.expect("start bridge");

    let health = http_get(bridge.port(), "/healthz").await;
    assert!(health.starts_with("HTTP/1.1 200 OK"), "got: {health}");

    let missing = http_get(bridge.port(), "/index.htm").await;
    assert!(missing.starts_with("HTTP/1.1 404"), "got: {missing}");
}

#[tokio::test]
async fn websocket_rejects_invalid_and_missing_tokens() {
    let bridge = Bridge::start_with_token(TOKEN).await.expect("start bridge");

    let bad_token = connect_async(format!("ws://127.0.0.1:{}/ws?token=nope", bridge.port())).await;
    match bad_token.expect_err("invalid token must be rejected") {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            assert_eq!(response.status(), 401);
        }
        other => panic!("unexpected handshake error: {other}"),
    }

    let no_token = connect_async(format!("ws://127.0.0.1:{}/ws", bridge.port())).await;
    match no_token.expect_err("missing token must be rejected") {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            assert_eq!(response.status(), 401);
        }
        other => panic!("unexpected handshake error: {other}"),
    }

    assert!(!bridge.client_connected());
}

#[tokio::test]
async fn websocket_accepts_the_launch_token() {
    let bridge = Bridge::start_with_token(TOKEN).await.expect("start bridge");
    let (_socket, response) = connect_async(bridge.ws_url()).await.expect("handshake");

    assert_eq!(response.status(), 101);
    assert!(bridge.wait_for_client(CONNECT_TIMEOUT).await);
}

#[tokio::test]
async fn commands_and_events_round_trip_over_the_bridge() {
    let bridge = Bridge::start_with_token(TOKEN).await.expect("start bridge");
    let mut events = bridge.subscribe();
    let (mut socket, _) = connect_async(bridge.ws_url()).await.expect("handshake");
    assert!(bridge.wait_for_client(CONNECT_TIMEOUT).await);

    // Rust -> helper page.
    let play = BackendCommand::play(&TrackRef::catalog("1440833098", "us"));
    bridge.send_command(&play).expect("send play");
    let frame = next_text(&mut socket).await;
    assert_eq!(
        frame,
        r#"{"type":"play","track_id":"1440833098","storefront":"us","is_library":false}"#
    );
    assert_eq!(BackendCommand::from_json(&frame).expect("parse"), play);

    // Helper page -> Rust.
    send_text(
        &mut socket,
        HelperEvent::Position { position_ms: 12_345 }
            .to_json()
            .expect("serialize"),
    )
    .await;
    let event = tokio::time::timeout(CONNECT_TIMEOUT, events.recv())
        .await
        .expect("timed out waiting for helper event")
        .expect("event channel open");
    assert_eq!(event, HelperEvent::Position { position_ms: 12_345 });

    send_text(&mut socket, HelperEvent::TrackEnded.to_json().expect("serialize")).await;
    let event = tokio::time::timeout(CONNECT_TIMEOUT, events.recv())
        .await
        .expect("timed out waiting for helper event")
        .expect("event channel open");
    assert_eq!(event, HelperEvent::TrackEnded);
}

#[tokio::test]
async fn sending_without_a_connected_helper_is_a_transport_error() {
    let bridge = Bridge::start_with_token(TOKEN).await.expect("start bridge");
    let err = bridge
        .send_command(&BackendCommand::Pause)
        .expect_err("no helper is connected");
    assert!(err.to_string().contains("not connected"), "got: {err}");
}

#[tokio::test]
async fn backend_connects_without_a_browser_and_forwards_both_directions() {
    let backend = MusicKitBackend::new_with_config(
        MusicKitConfig::default()
            .without_browser()
            .with_tokens("developer-jwt", "music-user-token"),
    );
    backend.start().await.expect("start bridge");
    let page_url = backend.page_url().await.expect("bridge is running");

    let (mut socket, _) = connect_async(ws_url_from_page_url(&page_url))
        .await
        .expect("handshake");
    assert!(backend.is_helper_connected().await);

    let mut events = backend.events();

    // The helper announces itself; the backend pushes credentials and volume.
    send_text(&mut socket, HelperEvent::Ready.to_json().expect("serialize")).await;
    let mut handshake = Vec::new();
    for _ in 0..2 {
        handshake.push(BackendCommand::from_json(&next_text(&mut socket).await).expect("parse"));
    }
    assert!(
        handshake.contains(&BackendCommand::Configure {
            developer_token: "developer-jwt".into(),
            music_user_token: "music-user-token".into(),
        }),
        "handshake: {handshake:?}"
    );
    assert!(
        handshake.contains(&BackendCommand::SetVolume { volume: 1.0 }),
        "handshake: {handshake:?}"
    );

    // Playback commands are delivered to the page.
    let track = TrackRef::catalog("1440833098", "us");
    backend.play(track.clone()).await.expect("play");
    assert_eq!(
        BackendCommand::from_json(&next_text(&mut socket).await).expect("parse"),
        BackendCommand::Play {
            track_id: "1440833098".into(),
            storefront: "us".into(),
            is_library: false,
        }
    );

    // Pause/seek/volume are forwarded too.
    backend.pause().await.expect("pause");
    assert_eq!(
        BackendCommand::from_json(&next_text(&mut socket).await).expect("parse"),
        BackendCommand::Pause
    );

    backend.seek(42_000).await.expect("seek");
    assert_eq!(
        BackendCommand::from_json(&next_text(&mut socket).await).expect("parse"),
        BackendCommand::Seek { position_ms: 42_000 }
    );

    backend.set_volume(0.25).await.expect("volume");
    assert_eq!(
        BackendCommand::from_json(&next_text(&mut socket).await).expect("parse"),
        BackendCommand::SetVolume { volume: 0.25 }
    );
    assert!((backend.volume() - 0.25).abs() < f32::EPSILON);

    // Helper events surface as playback events.
    send_text(
        &mut socket,
        HelperEvent::Position { position_ms: 42_500 }
            .to_json()
            .expect("serialize"),
    )
    .await;
    let event = tokio::time::timeout(CONNECT_TIMEOUT, events.recv())
        .await
        .expect("timed out waiting for playback event")
        .expect("event channel open");
    assert_eq!(event, PlaybackEvent::Position(42_500));

    backend.shutdown().await.expect("shutdown");
    assert!(backend.page_url().await.is_none());
    assert!(backend.pause().await.is_err());
}

#[tokio::test]
async fn reconnect_replays_credentials_volume_and_the_last_track() {
    let backend = MusicKitBackend::new_with_config(
        MusicKitConfig::default()
            .without_browser()
            .with_tokens("developer-jwt", "music-user-token"),
    );
    backend.start().await.expect("start bridge");
    let page_url = backend.page_url().await.expect("bridge is running");
    let ws_url = ws_url_from_page_url(&page_url);

    let library_track = TrackRef::library("i.abc123", "pl");
    backend.set_volume(0.5).await.expect("volume");

    let (mut first, _) = connect_async(&ws_url).await.expect("handshake");
    send_text(&mut first, HelperEvent::Ready.to_json().expect("serialize")).await;
    for _ in 0..2 {
        next_text(&mut first).await;
    }
    backend.play(library_track.clone()).await.expect("play");
    assert_eq!(
        BackendCommand::from_json(&next_text(&mut first).await).expect("parse"),
        BackendCommand::Play {
            track_id: "i.abc123".into(),
            storefront: "pl".into(),
            is_library: true,
        }
    );

    // Simulate a crashed helper page: drop the socket and wait for the bridge to notice.
    drop(first);
    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    while backend.is_helper_connected().await {
        assert!(tokio::time::Instant::now() < deadline, "bridge did not drop the client");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // A reconnecting helper is re-configured and resumes the active track.
    let (mut second, _) = connect_async(&ws_url).await.expect("handshake");
    send_text(&mut second, HelperEvent::Ready.to_json().expect("serialize")).await;

    let mut resent = Vec::new();
    for _ in 0..3 {
        resent.push(BackendCommand::from_json(&next_text(&mut second).await).expect("parse"));
    }
    assert!(
        resent.contains(&BackendCommand::Configure {
            developer_token: "developer-jwt".into(),
            music_user_token: "music-user-token".into(),
        }),
        "resync: {resent:?}"
    );
    assert!(
        resent.contains(&BackendCommand::SetVolume { volume: 0.5 }),
        "resync: {resent:?}"
    );
    assert!(
        resent.contains(&BackendCommand::play(&library_track)),
        "resync: {resent:?}"
    );

    backend.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn backend_requires_a_chromium_binary_when_browser_spawning_is_enabled() {
    let backend = MusicKitBackend::new_with_config(MusicKitConfig {
        chromium_path: Some(PathBuf::from("/definitely/not/a/chromium")),
        ..MusicKitConfig::default()
    });

    let err = backend.start().await.expect_err("missing binary must fail");
    assert!(err.to_string().contains("Chromium/Chrome"), "got: {err}");
}

/// Write a stand-in "browser" that records its pid and then sleeps.
#[cfg(target_os = "linux")]
fn fake_chromium(dir: &std::path::Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let marker = dir.join("helper.pid");
    let script = dir.join("fake-chromium");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho $$ > {}\nexec sleep 60\n", marker.display()),
    )
    .expect("write fake chromium");
    let mut permissions = std::fs::metadata(&script).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).expect("chmod fake chromium");

    (script, marker)
}

#[cfg(target_os = "linux")]
async fn wait_for_helper_pid(marker: &std::path::Path) -> u32 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(marker)
            && let Ok(pid) = text.trim().parse::<u32>()
        {
            return pid;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "helper browser never reported its pid"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(target_os = "linux")]
async fn wait_for_helper_exit(pid: u32) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "helper browser process {pid} was orphaned"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn shutdown_terminates_the_helper_browser() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (script, marker) = fake_chromium(dir.path());

    let backend = MusicKitBackend::new_with_config(MusicKitConfig {
        chromium_path: Some(script),
        ..MusicKitConfig::default()
    });
    backend.start().await.expect("start backend");

    let pid = wait_for_helper_pid(&marker).await;
    assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());

    backend.shutdown().await.expect("shutdown");
    wait_for_helper_exit(pid).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn dropping_the_backend_terminates_the_helper_browser() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (script, marker) = fake_chromium(dir.path());

    let pid = {
        let backend = MusicKitBackend::new_with_config(MusicKitConfig {
            chromium_path: Some(script),
            ..MusicKitConfig::default()
        });
        backend.start().await.expect("start backend");
        wait_for_helper_pid(&marker).await
    };

    wait_for_helper_exit(pid).await;
}
