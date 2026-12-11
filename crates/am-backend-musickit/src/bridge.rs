//! Loopback HTTP + WebSocket bridge between the Rust backend and the MusicKit JS page.
//!
//! The helper page is served over plain HTTP from `127.0.0.1:<ephemeral port>` and
//! opens a WebSocket back to the same server. Every request must carry the
//! per-launch random `?token=...` query parameter, so no other local process (and
//! no remote origin, since the listener is bound to loopback) can drive playback.
//!
//! Flow:
//!
//! ```text
//! Chromium (helper.html)  --HTTP GET /?token=...-->  Bridge  -> embedded HTML
//! Chromium (helper.html)  --WS    /ws?token=...  -->  Bridge  -> HelperEvent stream
//! MusicKitBackend         --WS command frame----->  Bridge  -> helper page
//! ```

use crate::protocol::{BackendCommand, HelperEvent};
use am_playback::{PlaybackError, Result};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Message, Role};
use tracing::{debug, warn};

/// Maximum accepted HTTP request head size (request line + headers).
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// How long a freshly accepted connection has to deliver its request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// Broadcast capacity for helper events fanned out to backend listeners.
const EVENT_CAPACITY: usize = 128;

/// A pending outbound command plus the session id that owns its receiver.
struct ClientSlot {
    session: u64,
    tx: mpsc::UnboundedSender<BackendCommand>,
}

/// State shared between the accept loop, individual sessions, and the backend.
struct BridgeShared {
    auth_token: String,
    events_tx: broadcast::Sender<HelperEvent>,
    client: Mutex<Option<ClientSlot>>,
    next_session: AtomicU64,
    connected: AtomicBool,
}

impl BridgeShared {
    fn attach_client(&self, session: u64, tx: mpsc::UnboundedSender<BackendCommand>) {
        let mut slot = self.lock_client();
        *slot = Some(ClientSlot { session, tx });
        self.connected.store(true, Ordering::SeqCst);
    }

    fn detach_client(&self, session: u64) {
        let mut slot = self.lock_client();
        if slot.as_ref().is_some_and(|held| held.session == session) {
            *slot = None;
        }
        self.connected.store(slot.is_some(), Ordering::SeqCst);
    }

    /// Poison-tolerant lock: a panicking session must not wedge the bridge.
    fn lock_client(&self) -> std::sync::MutexGuard<'_, Option<ClientSlot>> {
        self.client.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn send(&self, command: BackendCommand) -> Result<()> {
        let slot = self.lock_client();
        let Some(client) = slot.as_ref() else {
            return Err(PlaybackError::Transport(
                "MusicKit helper is not connected to the bridge".into(),
            ));
        };
        client.tx.send(command).map_err(|_| {
            PlaybackError::Transport("MusicKit helper WebSocket closed before send".into())
        })
    }
}

/// A running loopback bridge bound to an ephemeral `127.0.0.1` port.
///
/// Dropping the bridge stops accepting new connections; the helper page and any
/// open session end when the browser process is terminated (see [`crate::MusicKitBackend`]).
pub struct Bridge {
    addr: SocketAddr,
    shared: Arc<BridgeShared>,
    accept_task: JoinHandle<()>,
}

impl Bridge {
    /// Bind to an ephemeral loopback port with a fresh random auth token.
    pub async fn start() -> Result<Self> {
        Self::start_with_token(random_auth_token()).await
    }

    /// Bind to an ephemeral loopback port using an explicit auth token.
    pub async fn start_with_token(token: impl Into<String>) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|err| {
            PlaybackError::Transport(format!("failed to bind loopback bridge: {err}"))
        })?;
        let addr = listener.local_addr().map_err(|err| {
            PlaybackError::Transport(format!("failed to read loopback bridge address: {err}"))
        })?;

        let (events_tx, _) = broadcast::channel(EVENT_CAPACITY);
        let shared = Arc::new(BridgeShared {
            auth_token: token.into(),
            events_tx,
            client: Mutex::new(None),
            next_session: AtomicU64::new(0),
            connected: AtomicBool::new(false),
        });

        let accept_task = tokio::spawn(accept_loop(listener, Arc::clone(&shared)));

        Ok(Self {
            addr,
            shared,
            accept_task,
        })
    }

    /// Address the bridge is listening on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// TCP port of the bridge.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Per-launch random auth token required by every request.
    pub fn auth_token(&self) -> &str {
        &self.shared.auth_token
    }

    /// URL the helper page (and therefore the browser) must be pointed at.
    pub fn page_url(&self) -> String {
        format!("http://127.0.0.1:{}/?token={}", self.port(), self.auth_token())
    }

    /// WebSocket URL the helper page connects back to.
    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/ws?token={}", self.port(), self.auth_token())
    }

    /// Whether a helper page is currently connected over WebSocket.
    pub fn client_connected(&self) -> bool {
        self.shared.connected.load(Ordering::SeqCst)
    }

    /// Wait up to `timeout` for a helper page to connect.
    pub async fn wait_for_client(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        while tokio::time::Instant::now() < deadline {
            if self.client_connected() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.client_connected()
    }

    /// Send a command to the connected helper page.
    pub fn send_command(&self, command: &BackendCommand) -> Result<()> {
        self.shared.send(command.clone())
    }

    /// Subscribe to events streamed back by the helper page.
    pub fn subscribe(&self) -> broadcast::Receiver<HelperEvent> {
        self.shared.events_tx.subscribe()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

/// Generate a 128-bit random hex token for a single helper launch.
pub fn random_auth_token() -> String {
    format!("{:032x}", rand::random::<u128>())
}

async fn accept_loop(listener: TcpListener, shared: Arc<BridgeShared>) {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let shared = Arc::clone(&shared);
                tokio::spawn(async move {
                    if let Err(err) = handle_connection(stream, shared).await {
                        debug!(%peer, error = %err, "helper bridge connection finished");
                    }
                });
            }
            Err(err) => {
                warn!(error = %err, "helper bridge accept failed");
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
    }
}

async fn handle_connection(mut stream: TcpStream, shared: Arc<BridgeShared>) -> std::io::Result<()> {
    let head = match tokio::time::timeout(HEAD_TIMEOUT, read_request_head(&mut stream)).await {
        Ok(Ok(head)) => head,
        Ok(Err(err)) => return Err(err),
        Err(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out reading request head",
            ));
        }
    };

    let Some(request) = Request::parse(&head) else {
        return respond(&mut stream, 400, "Bad Request", "text/plain", "malformed request").await;
    };

    let authorized = request.query_param("token").as_deref() == Some(shared.auth_token.as_str());

    match request.path.as_str() {
        "/ws" => {
            if !authorized {
                return respond(
                    &mut stream,
                    401,
                    "Unauthorized",
                    "text/plain",
                    "invalid or missing token",
                )
                .await;
            }
            serve_websocket(stream, &shared, &request).await
        }
        "/" | "/index.html" => {
            if !authorized {
                return respond(
                    &mut stream,
                    401,
                    "Unauthorized",
                    "text/plain",
                    "invalid or missing token",
                )
                .await;
            }
            respond(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                crate::HELPER_HTML,
            )
            .await
        }
        "/healthz" => respond(&mut stream, 200, "OK", "text/plain", "ok").await,
        _ => respond(&mut stream, 404, "Not Found", "text/plain", "not found").await,
    }
}

async fn serve_websocket(
    mut stream: TcpStream,
    shared: &Arc<BridgeShared>,
    request: &Request,
) -> std::io::Result<()> {
    if !request.header_is("upgrade", "websocket") {
        return respond(
            &mut stream,
            400,
            "Bad Request",
            "text/plain",
            "expected a WebSocket upgrade",
        )
        .await;
    }

    let Some(key) = request.header("sec-websocket-key") else {
        return respond(
            &mut stream,
            400,
            "Bad Request",
            "text/plain",
            "missing Sec-WebSocket-Key",
        )
        .await;
    };

    let accept = derive_accept_key(key.as_bytes());
    let handshake = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(handshake.as_bytes()).await?;
    stream.flush().await?;

    let websocket = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
    let (mut sink, mut source) = websocket.split();

    let session = shared.next_session.fetch_add(1, Ordering::SeqCst);
    let (command_tx, mut command_rx) = mpsc::unbounded_channel::<BackendCommand>();
    shared.attach_client(session, command_tx);
    debug!(session, "MusicKit helper connected to bridge");

    loop {
        tokio::select! {
            incoming = source.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => match HelperEvent::from_json(text.as_str()) {
                        Ok(event) => {
                            let _ = shared.events_tx.send(event);
                        }
                        Err(err) => warn!(session, error = %err, "ignoring malformed helper event"),
                    },
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = sink.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        debug!(session, error = %err, "helper WebSocket error");
                        break;
                    }
                }
            }
            outgoing = command_rx.recv() => {
                let Some(command) = outgoing else { break };
                let frame = match command.to_json() {
                    Ok(json) => Message::Text(json.into()),
                    Err(err) => {
                        warn!(session, error = %err, "failed to serialize backend command");
                        continue;
                    }
                };
                if sink.send(frame).await.is_err() {
                    break;
                }
            }
        }
    }

    shared.detach_client(session);
    let _ = sink.close().await;
    debug!(session, "MusicKit helper disconnected from bridge");
    Ok(())
}

async fn read_request_head(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 512];
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed before request head",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            return Ok(String::from_utf8_lossy(&buffer).into_owned());
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "request head too large",
            ));
        }
    }
}

async fn respond(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}

/// Minimal parsed HTTP request head (method, path, query, lowercased headers).
struct Request {
    #[allow(dead_code)]
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
}

impl Request {
    fn parse(head: &str) -> Option<Self> {
        let mut lines = head.split("\r\n");
        let request_line = lines.next()?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next()?.to_string();
        let target = parts.next()?;
        let (path, query) = match target.split_once('?') {
            Some((path, query)) => (path.to_string(), query.to_string()),
            None => (target.to_string(), String::new()),
        };

        let mut headers = HashMap::new();
        for line in lines {
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }

        Some(Self {
            method,
            path,
            query,
            headers,
        })
    }

    fn query_param(&self, name: &str) -> Option<String> {
        self.query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (key == name).then(|| value.to_string())
        })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    fn header_is(&self, name: &str, expected: &str) -> bool {
        self.header(name)
            .is_some_and(|value| value.eq_ignore_ascii_case(expected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_request_target_and_query() {
        let head = "GET /ws?token=abc&other=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nSec-WebSocket-Key: k\r\n\r\n";
        let request = Request::parse(head).expect("parse");
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/ws");
        assert_eq!(request.query_param("token").as_deref(), Some("abc"));
        assert_eq!(request.header("sec-websocket-key"), Some("k"));
        assert!(request.query_param("missing").is_none());
    }

    #[test]
    fn rejects_malformed_request_line() {
        assert!(Request::parse("garbage").is_none());
    }

    #[test]
    fn tokens_are_random_hex() {
        let first = random_auth_token();
        let second = random_auth_token();
        assert_eq!(first.len(), 32);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }
}
