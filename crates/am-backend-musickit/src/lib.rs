//! Default MusicKit JS playback backend using the system Chromium/Chrome binary.
//!
//! The backend starts two pieces of infrastructure on first use:
//!
//! 1. A loopback HTTP + WebSocket [`Bridge`] on an ephemeral `127.0.0.1` port,
//!    protected by a random per-launch auth token.
//! 2. A Chromium/Chrome child process pointing at that bridge, running a minimal
//!    page that loads the official `musickit.js` v3 bundle (see `helper.html`).
//!
//! Playback commands travel Rust -> WebSocket -> page, and playback state travels
//! back as [`HelperEvent`]s which are translated into [`PlaybackEvent`]s. The
//! browser is supervised: if it exits unexpectedly it is restarted, and it is
//! always terminated on [`PlaybackBackend::shutdown`] and on `Drop`.

mod bridge;
mod protocol;

pub use bridge::{Bridge, random_auth_token};
pub use protocol::{BackendCommand, HelperEvent};

use am_playback::{PlaybackBackend, PlaybackError, PlaybackEvent, Result, TrackRef};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tokio::task::JoinHandle;
use tracing::{debug, error, warn};

/// Embedded MusicKit JS helper page served by the loopback bridge.
pub const HELPER_HTML: &str = include_str!("helper.html");

/// How long to wait for the helper page to connect before failing a command.
const HELPER_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Poll interval for detecting a crashed helper browser.
const CHILD_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Delay before retrying a failed browser relaunch.
const RELAUNCH_BACKOFF: Duration = Duration::from_secs(2);

/// Common Linux Chromium/Chrome binary names checked when no explicit path is configured.
pub const CHROMIUM_CANDIDATES: &[&str] = &[
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "brave-browser",
];

/// Locate an installed Chromium/Chrome binary on `PATH` (or validate an explicit override).
pub fn find_chromium_binary(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return path.is_file().then(|| path.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for candidate in CHROMIUM_CANDIDATES {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// Configuration for [`MusicKitBackend`].
#[derive(Debug, Clone)]
pub struct MusicKitConfig {
    /// Explicit Chromium/Chrome binary; searched on `PATH` when `None`.
    pub chromium_path: Option<PathBuf>,
    /// MusicKit developer JWT (`Authorization: Bearer ...`).
    pub developer_token: Option<String>,
    /// Apple Music user token (`Music-User-Token`).
    pub music_user_token: Option<String>,
    /// Run the helper browser headless (`--headless=new`) instead of in app mode.
    pub headless: bool,
    /// Spawn the helper browser at all. Disable to exercise the bridge and
    /// protocol without a Chromium installation (used by tests).
    pub spawn_browser: bool,
    /// Window size used for the app-mode helper window.
    pub window_size: (u32, u32),
    /// Extra command line flags appended to the browser invocation.
    pub extra_chromium_args: Vec<String>,
}

impl Default for MusicKitConfig {
    fn default() -> Self {
        Self {
            chromium_path: None,
            developer_token: None,
            music_user_token: None,
            headless: true,
            spawn_browser: true,
            window_size: (480, 320),
            extra_chromium_args: Vec::new(),
        }
    }
}

impl MusicKitConfig {
    /// Attach MusicKit credentials used to configure the helper page.
    pub fn with_tokens(
        mut self,
        developer_token: impl Into<String>,
        music_user_token: impl Into<String>,
    ) -> Self {
        self.developer_token = Some(developer_token.into());
        self.music_user_token = Some(music_user_token.into());
        self
    }

    /// Show the helper as a borderless app window instead of running headless.
    pub fn headful(mut self) -> Self {
        self.headless = false;
        self
    }

    /// Do not spawn a browser; only run the loopback bridge (used by tests).
    pub fn without_browser(mut self) -> Self {
        self.spawn_browser = false;
        self
    }

    /// Append extra command line flags to the browser invocation.
    pub fn with_extra_args(mut self, args: impl IntoIterator<Item = String>) -> Self {
        self.extra_chromium_args.extend(args);
        self
    }
}

/// Default MusicKit JS playback backend.
pub struct MusicKitBackend {
    config: MusicKitConfig,
    events_tx: broadcast::Sender<PlaybackEvent>,
    volume: Arc<AtomicU32>,
    last_track: Arc<Mutex<Option<TrackRef>>>,
    bridge: AsyncMutex<Option<Arc<Bridge>>>,
    pump: Mutex<Option<JoinHandle<()>>>,
    browser: Mutex<Option<BrowserSupervisor>>,
    shutting_down: AtomicBool,
}

impl Default for MusicKitBackend {
    fn default() -> Self {
        Self::new_with_config(MusicKitConfig::default())
    }
}

impl MusicKitBackend {
    /// Build a backend from `config` (identical to [`Self::new_with_config`]).
    pub fn new(config: MusicKitConfig) -> Self {
        Self::new_with_config(config)
    }

    /// Build a backend from `config`.
    pub fn new_with_config(config: MusicKitConfig) -> Self {
        let (events_tx, _) = broadcast::channel(64);
        Self {
            config,
            events_tx,
            volume: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            last_track: Arc::new(Mutex::new(None)),
            bridge: AsyncMutex::new(None),
            pump: Mutex::new(None),
            browser: Mutex::new(None),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// Configuration this backend was created with.
    pub fn config(&self) -> &MusicKitConfig {
        &self.config
    }

    /// Current output volume in the range `0.0..=1.0`.
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::SeqCst))
    }

    /// Start the loopback bridge (and the helper browser, unless disabled)
    /// without issuing a playback command.
    pub async fn start(&self) -> Result<()> {
        self.ensure_started().await.map(|_| ())
    }

    /// URL the helper page is served from, if the bridge is running.
    pub async fn page_url(&self) -> Option<String> {
        self.bridge
            .lock()
            .await
            .as_ref()
            .map(|bridge| bridge.page_url())
    }

    /// Whether the helper page currently holds an authenticated WebSocket.
    pub async fn is_helper_connected(&self) -> bool {
        self.bridge
            .lock()
            .await
            .as_ref()
            .is_some_and(|bridge| bridge.client_connected())
    }

    /// Bind the loopback bridge and, when enabled, launch the helper browser.
    async fn ensure_started(&self) -> Result<Arc<Bridge>> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(PlaybackError::NotReady);
        }

        let mut slot = self.bridge.lock().await;
        if let Some(bridge) = slot.as_ref() {
            return Ok(Arc::clone(bridge));
        }

        let bridge = Arc::new(Bridge::start().await?);
        *self.lock_pump() = Some(self.spawn_event_pump(&bridge));

        if self.config.spawn_browser {
            let chromium = find_chromium_binary(self.config.chromium_path.as_deref()).ok_or_else(
                || {
                    PlaybackError::Backend(format!(
                        "no Chromium/Chrome binary found (looked for {CHROMIUM_CANDIDATES:?} on PATH; set MusicKitConfig::chromium_path)"
                    ))
                },
            )?;
            let supervisor = BrowserSupervisor::launch(chromium, bridge.page_url(), &self.config)?;
            *self.lock_browser() = Some(supervisor);
        }

        *slot = Some(Arc::clone(&bridge));
        Ok(bridge)
    }

    /// Forward helper events to playback listeners and re-sync the page on reconnect.
    fn spawn_event_pump(&self, bridge: &Arc<Bridge>) -> JoinHandle<()> {
        let mut receiver = bridge.subscribe();
        let pump = HelperPump {
            bridge: Arc::clone(bridge),
            events_tx: self.events_tx.clone(),
            developer_token: self.config.developer_token.clone(),
            music_user_token: self.config.music_user_token.clone(),
            volume: Arc::clone(&self.volume),
            last_track: Arc::clone(&self.last_track),
        };
        tokio::spawn(async move { pump.run(&mut receiver).await })
    }

    /// Send `command` to the helper, waiting briefly for it to connect.
    async fn dispatch(&self, command: BackendCommand) -> Result<()> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(PlaybackError::NotReady);
        }
        let bridge = self.require_bridge().await?;
        if !bridge.client_connected() && !bridge.wait_for_client(HELPER_CONNECT_TIMEOUT).await {
            return Err(PlaybackError::Transport(
                "MusicKit helper did not connect to the loopback bridge in time".into(),
            ));
        }
        bridge.send_command(&command)
    }

    async fn require_bridge(&self) -> Result<Arc<Bridge>> {
        self.bridge
            .lock()
            .await
            .clone()
            .ok_or(PlaybackError::NotReady)
    }

    fn store_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Ordering::SeqCst);
    }

    fn lock_pump(&self) -> std::sync::MutexGuard<'_, Option<JoinHandle<()>>> {
        self.pump
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_browser(&self) -> std::sync::MutexGuard<'_, Option<BrowserSupervisor>> {
        self.browser
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_last_track(&self) -> std::sync::MutexGuard<'_, Option<TrackRef>> {
        self.last_track
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Terminate the helper browser (never leaving an orphan) and clean up its profile.
    fn stop_browser(&self) {
        let supervisor = self.lock_browser().take();
        if let Some(supervisor) = supervisor {
            supervisor.terminate();
        }
    }
}

impl Drop for MusicKitBackend {
    fn drop(&mut self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        self.stop_browser();
        if let Some(pump) = self.lock_pump().take() {
            pump.abort();
        }
    }
}

#[async_trait]
impl PlaybackBackend for MusicKitBackend {
    async fn play(&self, track: TrackRef) -> Result<()> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(PlaybackError::NotReady);
        }
        *self.lock_last_track() = Some(track.clone());
        self.ensure_started().await?;
        self.dispatch(BackendCommand::play(&track)).await
    }

    async fn pause(&self) -> Result<()> {
        self.dispatch(BackendCommand::Pause).await
    }

    async fn resume(&self) -> Result<()> {
        self.dispatch(BackendCommand::Resume).await
    }

    async fn seek(&self, position_ms: u64) -> Result<()> {
        self.dispatch(BackendCommand::Seek { position_ms }).await
    }

    async fn set_volume(&self, volume: f32) -> Result<()> {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err(PlaybackError::InvalidArgument(format!(
                "volume must be in 0.0..=1.0, got {volume}"
            )));
        }
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(PlaybackError::NotReady);
        }
        self.store_volume(volume);

        // A not-yet-started backend only records the volume; it is pushed to the
        // page as part of the `Ready` handshake once the helper connects.
        let bridge = { self.bridge.lock().await.clone() };
        match bridge {
            Some(bridge) if bridge.client_connected() => {
                bridge.send_command(&BackendCommand::SetVolume { volume })
            }
            _ => Ok(()),
        }
    }

    fn events(&self) -> broadcast::Receiver<PlaybackEvent> {
        self.events_tx.subscribe()
    }

    async fn shutdown(&self) -> Result<()> {
        self.shutting_down.store(true, Ordering::SeqCst);

        let bridge = self.bridge.lock().await.take();
        if let Some(bridge) = bridge {
            let _ = bridge.send_command(&BackendCommand::Shutdown);
        }
        if let Some(pump) = self.lock_pump().take() {
            pump.abort();
        }
        self.stop_browser();
        Ok(())
    }
}

/// Translates helper events into playback events and keeps the page in sync.
struct HelperPump {
    bridge: Arc<Bridge>,
    events_tx: broadcast::Sender<PlaybackEvent>,
    developer_token: Option<String>,
    music_user_token: Option<String>,
    volume: Arc<AtomicU32>,
    last_track: Arc<Mutex<Option<TrackRef>>>,
}

impl HelperPump {
    async fn run(self, receiver: &mut broadcast::Receiver<HelperEvent>) {
        loop {
            match receiver.recv().await {
                Ok(HelperEvent::Ready) => self.resync(),
                Ok(event) => {
                    if let Some(playback) = event.to_playback_event() {
                        let _ = self.events_tx.send(playback);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(skipped, "MusicKit helper event stream lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }

    /// Re-push credentials, volume, and the last requested track after the helper
    /// (re)connects — e.g. after a browser crash and restart.
    fn resync(&self) {
        if let (Some(developer_token), Some(music_user_token)) =
            (&self.developer_token, &self.music_user_token)
        {
            self.send(BackendCommand::Configure {
                developer_token: developer_token.clone(),
                music_user_token: music_user_token.clone(),
            });
        }

        let volume = f32::from_bits(self.volume.load(Ordering::SeqCst));
        self.send(BackendCommand::SetVolume { volume });

        let track = self
            .last_track
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if let Some(track) = track {
            self.send(BackendCommand::play(&track));
        }
    }

    fn send(&self, command: BackendCommand) {
        if let Err(err) = self.bridge.send_command(&command) {
            debug!(error = %err, "could not push command to MusicKit helper");
        }
    }
}

/// Owns the Chromium/Chrome child process and restarts it if it dies.
struct BrowserSupervisor {
    user_data_dir: PathBuf,
    child: Arc<Mutex<Option<Child>>>,
    stopping: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl BrowserSupervisor {
    fn launch(chromium: PathBuf, url: String, config: &MusicKitConfig) -> Result<Self> {
        let user_data_dir = create_profile_dir()?;
        let args = browser_args(&url, &user_data_dir, config);
        let child = Arc::new(Mutex::new(None));
        spawn_browser_process(&chromium, &args, &child)?;

        let stopping = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(supervise_browser(
            chromium,
            args,
            Arc::clone(&child),
            Arc::clone(&stopping),
        ));

        Ok(Self {
            user_data_dir,
            child,
            stopping,
            task,
        })
    }

    /// Stop supervising, kill the child (if any), reap it, and delete its profile.
    fn terminate(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.task.abort();

        let child = self
            .child
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }

        let _ = std::fs::remove_dir_all(&self.user_data_dir);
    }
}

async fn supervise_browser(
    chromium: PathBuf,
    args: Vec<String>,
    child: Arc<Mutex<Option<Child>>>,
    stopping: Arc<AtomicBool>,
) {
    let mut ticker = tokio::time::interval(CHILD_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        ticker.tick().await;
        if stopping.load(Ordering::SeqCst) {
            return;
        }

        let exited = {
            let mut slot = child
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match slot.as_mut() {
                Some(process) => match process.try_wait() {
                    Ok(status) => status,
                    Err(err) => {
                        warn!(error = %err, "failed to poll MusicKit helper browser");
                        None
                    }
                },
                None => return,
            }
        };

        let Some(status) = exited else { continue };
        if stopping.load(Ordering::SeqCst) {
            return;
        }

        warn!(?status, "MusicKit helper browser exited unexpectedly; restarting");
        if let Err(err) = spawn_browser_process(&chromium, &args, &child) {
            error!(error = %err, "failed to restart MusicKit helper browser");
            tokio::time::sleep(RELAUNCH_BACKOFF).await;
        }
    }
}

fn spawn_browser_process(
    chromium: &Path,
    args: &[String],
    slot: &Mutex<Option<Child>>,
) -> Result<()> {
    let child = Command::new(chromium)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| {
            PlaybackError::Backend(format!(
                "failed to launch {} for the MusicKit helper: {err}",
                chromium.display()
            ))
        })?;
    debug!(pid = child.id(), "launched MusicKit helper browser");

    let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(mut previous) = slot.replace(child) {
        let _ = previous.wait();
    }
    Ok(())
}

fn create_profile_dir() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "am-musickit-{}-{:016x}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| {
        PlaybackError::Backend(format!(
            "failed to create helper profile directory {}: {err}",
            dir.display()
        ))
    })?;
    Ok(dir)
}

/// Lightweight browser flags: no first-run noise, audio autoplay allowed,
/// isolated throwaway profile, and a hidden window.
fn browser_args(url: &str, user_data_dir: &Path, config: &MusicKitConfig) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", user_data_dir.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--autoplay-policy=no-user-gesture-required".to_string(),
        "--disable-background-networking".to_string(),
        "--disable-features=Translate,MediaRouter".to_string(),
        format!(
            "--window-size={},{}",
            config.window_size.0, config.window_size.1
        ),
    ];

    if config.headless {
        args.push("--headless=new".to_string());
        args.push("--disable-gpu".to_string());
        args.push(url.to_string());
    } else {
        args.push(format!("--app={url}"));
    }

    args.extend(config.extra_chromium_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_args_include_autoplay_and_profile() {
        let dir = Path::new("/tmp/am-test-profile");
        let args = browser_args("http://127.0.0.1:1234/?token=abc", dir, &MusicKitConfig::default());

        assert!(args.iter().any(|arg| arg == "--headless=new"));
        assert!(args.iter().any(|arg| arg == "--no-first-run"));
        assert!(
            args.iter()
                .any(|arg| arg == "--autoplay-policy=no-user-gesture-required")
        );
        assert!(args.iter().any(|arg| arg == "--user-data-dir=/tmp/am-test-profile"));
        assert!(
            args.iter()
                .any(|arg| arg == "http://127.0.0.1:1234/?token=abc")
        );
        assert!(!args.iter().any(|arg| arg.starts_with("--app=")));
    }

    #[test]
    fn headful_args_use_app_mode_and_extra_flags() {
        let config = MusicKitConfig::default()
            .headful()
            .with_extra_args(["--no-sandbox".to_string()]);
        let args = browser_args("http://127.0.0.1:1/?token=t", Path::new("/tmp/p"), &config);

        assert!(!args.iter().any(|arg| arg == "--headless=new"));
        assert!(
            args.iter()
                .any(|arg| arg == "--app=http://127.0.0.1:1/?token=t")
        );
        assert!(args.iter().any(|arg| arg == "--no-sandbox"));
    }

    #[test]
    fn config_builders_set_expected_fields() {
        let config = MusicKitConfig::default()
            .with_tokens("dev", "user")
            .without_browser();
        assert_eq!(config.developer_token.as_deref(), Some("dev"));
        assert_eq!(config.music_user_token.as_deref(), Some("user"));
        assert!(!config.spawn_browser);
        assert!(config.headless);
    }

    #[test]
    fn explicit_chromium_path_must_exist() {
        assert!(find_chromium_binary(Some(Path::new("/definitely/not/here"))).is_none());
    }

    #[test]
    fn helper_page_is_embedded_with_musickit_cdn() {
        assert!(HELPER_HTML.contains("js-cdn.music.apple.com/musickit/v3/musickit.js"));
        assert!(HELPER_HTML.contains("/ws?token="));
    }

    #[test]
    fn profile_directories_are_unique() {
        let first = create_profile_dir().expect("create");
        let second = create_profile_dir().expect("create");
        assert_ne!(first, second);
        assert!(first.is_dir());
        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
    }
}
