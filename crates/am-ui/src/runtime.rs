//! Live async plumbing for the `am` window.
//!
//! [`AppRuntime`] owns everything that cannot live on the gpui thread:
//!
//! * a multi-threaded Tokio runtime, started before the GPUI event loop so
//!   network, CDM, and audio tasks make progress while the UI renders;
//! * the active [`am_playback::PlaybackBackend`] — the in-process Widevine CDM
//!   native pipeline when credentials and `libwidevinecdm.so` are available, the
//!   mock backend otherwise ([`BackendStatus`] always says which, and why);
//! * the shared [`am_core::PlaybackController`] and [`am_core::EventBus`];
//! * the [`am_mpris::MprisService`] plus the bridge that maps D-Bus commands onto
//!   the controller;
//! * the SQLite library cache, the artwork disk cache, and the live
//!   [`am_api::AppleMusicClient`].
//!
//! Futures are dispatched onto the Tokio runtime and observed through
//! [`tokio::sync::oneshot`] receivers, because a reqwest/Tokio future must not be
//! polled from GPUI's executor. [`await_task`] adapts a receiver back into an
//! `async` result for `cx.spawn(..)` bodies.

use crate::data::{CardKind, LibrarySnapshot, MediaCard, SearchSnapshot};
use am_api::{
    AppleMusicClient, Artwork, MediaItem, SearchType, SyncedLyrics, TokenPair,
    fetch_web_developer_token,
};
use am_backend_cdm::{CdmEngine, WidevineCdmFactory, apple_playback_pair, default_cdm_paths};
use am_backend_mock::MockBackend;
use am_backend_native::{Fetcher, NativeBackend};
use am_core::{
    AppConfig, AppPaths, ArtworkCache, BackendKind, CacheStats, ChainedTokenStore, EventBus,
    FileTokenStore, LibraryCache, PlaybackController, PlaybackSnapshot, RepeatMode, TokenStore,
};
use am_mpris::{CommandReceiver, MprisCommand, MprisService};
use am_playback::{PlaybackBackend, TrackRef};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::{Semaphore, oneshot};
use tracing::{debug, warn};

/// Items pulled per collection during a live library sync.
const SYNC_LIMIT: u32 = 100;
/// Maximum rows read back from the SQLite cache per section (effectively uncapped).
const CACHE_PAGE: usize = 100_000;
/// Maximum concurrent network artwork downloads (disk cache hits bypass this).
const ARTWORK_CONCURRENCY: usize = 12;
/// Thumbnail edge, in pixels, requested from Apple's artwork CDN.
pub const ARTWORK_SIZE: u32 = 240;
/// How long boot may spend fetching the public web developer token.
const BOOT_TOKEN_TIMEOUT: Duration = Duration::from_secs(5);
/// How long boot may spend connecting to the session D-Bus.
const MPRIS_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Resource types requested from the live catalog search.
pub const SEARCH_TYPES: [SearchType; 4] = [
    SearchType::Songs,
    SearchType::Albums,
    SearchType::Artists,
    SearchType::Playlists,
];

/// Which backend the window is actually driving, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendStatus {
    /// The in-process Widevine CDM pipeline is live.
    CdmNative {
        /// `libwidevinecdm.so` the CDM factory is pinned to.
        cdm_path: PathBuf,
    },
    /// The window fell back to the in-memory backend; playback is silent.
    MockFallback {
        /// User-facing explanation, shown in the status strip and Settings.
        reason: String,
    },
}

impl BackendStatus {
    /// Whether real audio is being driven through the CDM pipeline.
    pub fn is_live(&self) -> bool {
        matches!(self, Self::CdmNative { .. })
    }

    /// Whether the in-memory fallback backend is active.
    pub fn is_fallback(&self) -> bool {
        !self.is_live()
    }

    /// Short label for the Settings screen and status chips.
    pub fn headline(&self) -> &'static str {
        if self.is_live() {
            "CDM Native"
        } else {
            "Mock Fallback"
        }
    }

    /// One-line detail: the pinned CDM path, or the fallback reason.
    pub fn detail(&self) -> String {
        match self {
            Self::CdmNative { cdm_path } => format!("Widevine CDM: {}", cdm_path.display()),
            Self::MockFallback { reason } => reason.clone(),
        }
    }

    /// Pinned CDM library, when the CDM pipeline is live.
    pub fn cdm_path(&self) -> Option<&Path> {
        match self {
            Self::CdmNative { cdm_path } => Some(cdm_path),
            Self::MockFallback { .. } => None,
        }
    }

    /// Why the mock backend is in use, when it is.
    pub fn fallback_reason(&self) -> Option<&str> {
        match self {
            Self::CdmNative { .. } => None,
            Self::MockFallback { reason } => Some(reason),
        }
    }
}

/// Pick the backend the window should drive.
///
/// Pure, so the selection rules are unit-tested without a CDM, tokens, or a
/// window: CDM playback needs the configured `Cdm` backend, a Music-User-Token,
/// a developer token, and a discoverable `libwidevinecdm.so`. Anything missing
/// degrades to the mock backend with a reason the GUI can display.
pub fn select_backend(
    kind: BackendKind,
    has_music_user_token: bool,
    has_developer_token: bool,
    cdm_path: Option<PathBuf>,
) -> BackendStatus {
    let fallback = |reason: &str| BackendStatus::MockFallback {
        reason: reason.to_string(),
    };

    match kind {
        BackendKind::Cdm => {
            if !has_music_user_token {
                return fallback(
                    "Music-User-Token is not configured — paste it in Settings to enable CDM playback",
                );
            }
            if !has_developer_token {
                return fallback(
                    "no Apple Music developer token — save one, or check the network connection used to fetch the public web token",
                );
            }
            match cdm_path {
                Some(cdm_path) => BackendStatus::CdmNative { cdm_path },
                None => fallback(
                    "no libwidevinecdm.so found — install Google Chrome or Chromium, or set `cdm_path` in config.toml",
                ),
            }
        }
        BackendKind::Native => fallback(
            "config.toml selects the CDM-free native backend, which cannot decrypt Apple Music's protected streams",
        ),
        BackendKind::MusicKit => {
            fallback("config.toml selects the MusicKit bridge, which this build does not include")
        }
        BackendKind::Mock => fallback("config.toml selects the mock backend"),
    }
}

/// Candidate `libwidevinecdm.so` files on this system, most preferred first.
pub fn cdm_candidates() -> Vec<PathBuf> {
    default_cdm_paths()
}

/// First candidate that actually exists on disk.
pub fn discovered_cdm_path() -> Option<PathBuf> {
    cdm_candidates().into_iter().find(|path| path.is_file())
}

/// Resolve the CDM library the window should use.
///
/// `config.cdm_path` wins when set; otherwise the system is probed with
/// [`CdmEngine::find`], which loads the library and checks the CDM interface, so
/// a stale or ABI-incompatible install is reported instead of failing later.
pub fn probe_cdm(config: &AppConfig) -> Result<PathBuf, String> {
    if let Some(path) = config.cdm_path.clone() {
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "configured cdm_path does not exist: {}",
                path.display()
            ))
        };
    }

    // Loads the library and checks the CDM interface, so an ABI-incompatible
    // install surfaces here instead of at the first playback attempt.
    CdmEngine::find().map_err(|err| err.to_string())?;
    discovered_cdm_path().ok_or_else(|| "no libwidevinecdm.so found on this system".to_string())
}

/// Apple artwork URL -> downloaded file on disk, so views can render real images.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ArtworkMap {
    paths: HashMap<String, PathBuf>,
}

impl ArtworkMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a downloaded artwork file. Returns `true` when the entry is new.
    pub fn insert(&mut self, url: impl Into<String>, path: PathBuf) -> bool {
        self.paths.insert(url.into(), path).is_none()
    }

    /// Local file for `url`, when it has already been downloaded.
    pub fn path(&self, url: &str) -> Option<PathBuf> {
        self.paths.get(url).cloned()
    }

    pub fn contains(&self, url: &str) -> bool {
        self.paths.contains_key(url)
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
}

/// Result of a live library sync, ready for the SQLite cache and the GUI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibrarySyncReport {
    pub songs: usize,
    pub albums: usize,
    pub artists: usize,
    pub playlists: usize,
    /// Freshly downloaded library, mirroring what was written to the cache.
    pub snapshot: LibrarySnapshot,
}

impl LibrarySyncReport {
    pub fn total(&self) -> usize {
        self.songs + self.albums + self.artists + self.playlists
    }
}

/// Everything a hot reload produced: a new controller plus the state to show.
pub struct ReloadOutcome {
    pub controller: Arc<PlaybackController>,
    pub status: BackendStatus,
    pub client: Option<AppleMusicClient>,
    pub tokens: TokenPair,
    pub storefront: Option<String>,
}

/// Shared handle to the *current* [`PlaybackController`].
///
/// The controller is rebuilt when credentials or the CDM change; the event pump,
/// the MPRIS bridge, and in-flight GUI tasks all read through this handle so they
/// always drive the live controller.
#[derive(Clone)]
pub struct ControllerHandle {
    inner: Arc<RwLock<Arc<PlaybackController>>>,
}

impl ControllerHandle {
    pub fn new(controller: Arc<PlaybackController>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(controller)),
        }
    }

    /// Current controller.
    pub fn get(&self) -> Arc<PlaybackController> {
        Arc::clone(&self.inner.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Swap in a new controller, returning the previous one.
    pub fn replace(&self, controller: Arc<PlaybackController>) -> Arc<PlaybackController> {
        let mut slot = self.inner.write().unwrap_or_else(|e| e.into_inner());
        std::mem::replace(&mut *slot, controller)
    }
}

/// Await a dispatched task, folding a dropped task into an error message.
pub async fn await_task<T>(receiver: oneshot::Receiver<Result<T, String>>) -> Result<T, String> {
    match receiver.await {
        Ok(result) => result,
        Err(_) => Err("the async runtime dropped this task".to_string()),
    }
}

impl std::fmt::Debug for AppRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppRuntime")
            .field("backend", &self.status().headline())
            .field("storefront", &self.storefront())
            .field("mpris", &self.mpris_connected())
            .finish_non_exhaustive()
    }
}

/// The live application runtime behind the window.
pub struct AppRuntime {
    runtime: Runtime,
    events: EventBus,
    controller: ControllerHandle,
    status: RwLock<BackendStatus>,
    config: RwLock<AppConfig>,
    tokens: RwLock<Option<TokenPair>>,
    client: RwLock<Option<AppleMusicClient>>,
    storefront: RwLock<String>,
    cache: Arc<Mutex<Option<LibraryCache>>>,
    artwork: Option<ArtworkCache>,
    artwork_sem: Arc<Semaphore>,
    http: reqwest::Client,
    paths: Option<AppPaths>,
    mpris: Option<MprisService>,
    bridge: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl AppRuntime {
    /// Open the runtime, resolve credentials, and start the live backend.
    ///
    /// Never fails: anything missing (config, tokens, CDM, D-Bus) degrades to the
    /// mock backend with a [`BackendStatus::MockFallback`] reason, so the window
    /// always opens.
    pub fn boot() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_all()
            .thread_name("am-runtime")
            .build()
            .expect("failed to start the apple-music-rs async runtime");

        let paths = AppPaths::resolve().ok();
        let config = paths
            .as_ref()
            .and_then(|paths| AppConfig::load(&paths.config_file()).ok())
            .unwrap_or_default();
        let store = paths
            .as_ref()
            .map(|paths| ChainedTokenStore::new(FileTokenStore::new(paths.tokens_file())));
        let artwork = paths
            .as_ref()
            .and_then(|paths| ArtworkCache::open(paths.artwork_dir()).ok());
        let cache =
            Arc::new(Mutex::new(paths.as_ref().and_then(|paths| {
                LibraryCache::open(&paths.database_file()).ok()
            })));

        let events = EventBus::default();

        // Resolve credentials, auto-fetching the public web developer JWT when a
        // stored Music-User-Token has no companion developer token.
        let mut tokens = store
            .as_ref()
            .and_then(|store| store.load().ok())
            .flatten()
            .filter(|tokens| {
                !tokens.developer_token.trim().is_empty() || tokens.music_user_token.is_some()
            });
        let mut token_error = None;
        if let Some(pair) = tokens.clone()
            && pair.music_user_token.is_some()
            && pair.developer_token.trim().is_empty()
        {
            let fetched = runtime.block_on(async {
                tokio::time::timeout(BOOT_TOKEN_TIMEOUT, fetch_web_developer_token()).await
            });
            match fetched {
                Ok(Ok(developer_token)) => {
                    let updated = TokenPair::new(developer_token, pair.music_user_token.clone());
                    if let Some(store) = store.as_ref()
                        && let Err(err) = store.save(&updated)
                    {
                        warn!(%err, "failed to persist the fetched developer token");
                    }
                    tokens = Some(updated);
                }
                Ok(Err(err)) => token_error = Some(err.to_string()),
                Err(_) => token_error = Some("developer token request timed out".to_string()),
            }
        }

        let has_user_token = tokens
            .as_ref()
            .and_then(|tokens| tokens.music_user_token.as_deref())
            .is_some_and(|token| !token.trim().is_empty());
        let has_developer_token = tokens
            .as_ref()
            .is_some_and(|tokens| !tokens.developer_token.trim().is_empty());

        let cdm = probe_cdm(&config);
        let status = select_backend(
            config.backend,
            has_user_token,
            has_developer_token,
            cdm.as_ref().ok().cloned(),
        );
        // Prefer the specific boot failure over the generic selection message.
        let status = match (&status, &cdm, &token_error) {
            (BackendStatus::MockFallback { .. }, Err(cdm_error), _)
                if has_user_token && has_developer_token =>
            {
                BackendStatus::MockFallback {
                    reason: cdm_error.clone(),
                }
            }
            (BackendStatus::MockFallback { .. }, _, Some(token_error))
                if has_user_token && !has_developer_token =>
            {
                BackendStatus::MockFallback {
                    reason: format!("developer token unavailable: {token_error}"),
                }
            }
            _ => status,
        };

        let client = tokens.as_ref().and_then(|tokens| {
            AppleMusicClient::with_tokens(tokens.clone())
                .map_err(|err| warn!(%err, "failed to build the Apple Music client"))
                .ok()
        });

        let storefront = if let Some(sf) = config.storefront.clone() {
            sf
        } else if let Some(ref api) = client {
            match runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(3), api.get_user_storefront()).await
            }) {
                Ok(Ok(sf)) => sf.id,
                Ok(Err(err)) => {
                    debug!(%err, "failed to resolve user storefront; defaulting to us");
                    "us".to_string()
                }
                Err(_) => {
                    debug!("storefront resolution timed out; defaulting to us");
                    "us".to_string()
                }
            }
        } else {
            "us".to_string()
        };

        let backend = build_backend(&status, tokens.as_ref());
        let controller = {
            // `PlaybackController::new` spawns its event loop, so it needs a
            // runtime context even though it is created from the GPUI thread.
            let _enter = runtime.enter();
            Arc::new(PlaybackController::new(backend, events.clone()))
        };
        let controller = ControllerHandle::new(controller);

        let mpris = match runtime.block_on(async {
            tokio::time::timeout(MPRIS_CONNECT_TIMEOUT, MprisService::start(events.clone())).await
        }) {
            Ok(Ok(service)) => Some(service),
            Ok(Err(err)) => {
                debug!(%err, "MPRIS2 unavailable; continuing without D-Bus media keys");
                None
            }
            Err(_) => {
                debug!("MPRIS2 session bus timed out; continuing without D-Bus media keys");
                None
            }
        };
        let bridge = mpris
            .as_ref()
            .and_then(|service| match service.take_commands() {
                Ok(commands) => {
                    Some(runtime.spawn(run_command_bridge(commands, controller.clone())))
                }
                Err(err) => {
                    warn!(%err, "failed to take the MPRIS2 command channel");
                    None
                }
            });

        Self {
            runtime,
            events,
            controller,
            status: RwLock::new(status),
            config: RwLock::new(config),
            tokens: RwLock::new(tokens),
            client: RwLock::new(client),
            storefront: RwLock::new(storefront),
            cache,
            artwork,
            artwork_sem: Arc::new(Semaphore::new(ARTWORK_CONCURRENCY)),
            http: reqwest::Client::new(),
            paths,
            mpris,
            bridge: Mutex::new(bridge),
        }
    }

    // ---- accessors -------------------------------------------------------

    pub fn events(&self) -> EventBus {
        self.events.clone()
    }

    /// Current controller; call [`ControllerHandle::get`] again after a reload.
    pub fn controller(&self) -> Arc<PlaybackController> {
        self.controller.get()
    }

    pub fn controller_handle(&self) -> ControllerHandle {
        self.controller.clone()
    }

    pub fn status(&self) -> BackendStatus {
        self.status
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Whether real CDM playback is active.
    pub fn is_live(&self) -> bool {
        self.status().is_live()
    }

    /// Whether a live API client is configured.
    pub fn is_authenticated(&self) -> bool {
        self.client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    pub fn client(&self) -> Option<AppleMusicClient> {
        self.client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn tokens(&self) -> Option<TokenPair> {
        self.tokens
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn storefront(&self) -> String {
        self.storefront
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_storefront(&self, storefront: impl Into<String>) {
        *self.storefront.write().unwrap_or_else(|e| e.into_inner()) = storefront.into();
    }

    pub fn config(&self) -> AppConfig {
        self.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Configured backend from `config.toml`, before any fallback.
    pub fn configured_backend(&self) -> BackendKind {
        self.config().backend
    }

    /// Whether the MPRIS2 service connected to the session bus.
    pub fn mpris_connected(&self) -> bool {
        self.mpris.is_some()
    }

    /// CDM library in use, or the first one discovered on this system.
    pub fn cdm_path(&self) -> Option<PathBuf> {
        self.status()
            .cdm_path()
            .map(Path::to_path_buf)
            .or_else(discovered_cdm_path)
    }

    /// Where downloaded artwork thumbnails live.
    pub fn artwork_dir(&self) -> Option<PathBuf> {
        self.artwork.as_ref().map(|cache| cache.dir().to_path_buf())
    }

    /// Paths used by the app (config, tokens, SQLite, artwork).
    pub fn paths(&self) -> Option<&AppPaths> {
        self.paths.as_ref()
    }

    /// Persistent token store for the current config directory.
    fn token_store(&self) -> Option<ChainedTokenStore<FileTokenStore>> {
        self.paths
            .as_ref()
            .map(|paths| ChainedTokenStore::new(FileTokenStore::new(paths.tokens_file())))
    }

    /// Counts from the local SQLite cache.
    pub fn cache_stats(&self) -> Option<CacheStats> {
        let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().and_then(|cache| cache.stats().ok())
    }

    /// Read the whole cached library back out of SQLite.
    pub fn read_library(&self) -> Option<LibrarySnapshot> {
        let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let cache = guard.as_ref()?;
        Some(LibrarySnapshot {
            songs: cache.list_songs(CACHE_PAGE, 0).ok()?,
            albums: cache.list_albums(CACHE_PAGE, 0).ok()?,
            artists: cache.list_artists(CACHE_PAGE, 0).ok()?,
            playlists: cache.list_playlists(CACHE_PAGE, 0).ok()?,
        })
    }

    // ---- transport -------------------------------------------------------

    fn dispatch<T, F>(&self, future: F) -> oneshot::Receiver<Result<T, String>>
    where
        F: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(future.await);
        });
        rx
    }

    pub fn snapshot(&self) -> oneshot::Receiver<Result<PlaybackSnapshot, String>> {
        let controller = self.controller();
        self.dispatch(async move { Ok(controller.snapshot().await) })
    }

    pub fn play_queue(
        &self,
        items: Vec<am_core::QueueItem>,
        start_index: usize,
    ) -> oneshot::Receiver<Result<Option<am_core::QueueItem>, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .play_queue(items, start_index)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn set_queue(
        &self,
        items: Vec<am_core::QueueItem>,
        start_index: Option<usize>,
    ) -> oneshot::Receiver<Result<Option<am_core::QueueItem>, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .set_queue(items, start_index)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn toggle_play_pause(&self) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .toggle_play_pause()
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn next(&self) -> oneshot::Receiver<Result<Option<am_core::QueueItem>, String>> {
        let controller = self.controller();
        self.dispatch(async move { controller.next().await.map_err(|err| err.to_string()) })
    }

    pub fn previous(&self) -> oneshot::Receiver<Result<Option<am_core::QueueItem>, String>> {
        let controller = self.controller();
        self.dispatch(async move { controller.previous().await.map_err(|err| err.to_string()) })
    }

    pub fn seek(&self, position_ms: u64) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .seek(position_ms)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn set_volume(&self, volume: f32) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .set_volume(volume)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn set_repeat(&self, mode: RepeatMode) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .set_repeat(mode)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn set_shuffle(&self, enabled: bool) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .set_shuffle(enabled)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn enqueue_next(&self, item: am_core::QueueItem) -> oneshot::Receiver<Result<u64, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .enqueue_next(item)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn enqueue_many_next(
        &self,
        items: Vec<am_core::QueueItem>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .enqueue_many_next(items)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn enqueue_back(&self, item: am_core::QueueItem) -> oneshot::Receiver<Result<u64, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .enqueue_back(item)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn enqueue_many_back(
        &self,
        items: Vec<am_core::QueueItem>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .enqueue_many_back(items)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn remove_from_queue(
        &self,
        index: usize,
    ) -> oneshot::Receiver<Result<Option<am_core::QueueItem>, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .remove_from_queue(index)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn move_queue_item(
        &self,
        from: usize,
        to: usize,
    ) -> oneshot::Receiver<Result<bool, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .move_queue_item(from, to)
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn clear_up_next(&self) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .clear_up_next()
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn clear_history(&self) -> oneshot::Receiver<Result<(), String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .clear_history()
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn play_now_keeping_up_next(
        &self,
        item: am_core::QueueItem,
    ) -> oneshot::Receiver<Result<Option<am_core::QueueItem>, String>> {
        let controller = self.controller();
        self.dispatch(async move {
            controller
                .play_now_keeping_up_next(item)
                .await
                .map_err(|err| err.to_string())
        })
    }

    // ---- library mutations & autoplay -----------------------------------

    /// Favorite (`favorite = true`) or unfavorite (`favorite = false`) a song via Apple Music ratings.
    pub fn set_song_favorite(
        &self,
        song_id: String,
        is_library: bool,
        favorite: bool,
    ) -> oneshot::Receiver<Result<(), String>> {
        let client = self.client();
        self.dispatch(async move {
            let Some(client) = client else {
                return Ok(());
            };
            let res = if favorite {
                client.set_song_rating(&song_id, is_library, 1).await
            } else {
                client.delete_song_rating(&song_id, is_library).await
            };
            res.map_err(|err| err.to_string())
        })
    }

    /// Favorite or unfavorite an album via Apple Music ratings.
    pub fn set_album_favorite(
        &self,
        album_id: String,
        is_library: bool,
        favorite: bool,
    ) -> oneshot::Receiver<Result<(), String>> {
        let client = self.client();
        self.dispatch(async move {
            let Some(client) = client else {
                return Ok(());
            };
            let res = if favorite {
                client.set_album_rating(&album_id, is_library, 1).await
            } else {
                client.delete_album_rating(&album_id, is_library).await
            };
            res.map_err(|err| err.to_string())
        })
    }

    /// Add catalog songs, albums, or playlists to the user's Apple Music library.
    pub fn add_to_library(
        &self,
        song_ids: Vec<String>,
        album_ids: Vec<String>,
        playlist_ids: Vec<String>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let client = self.client();
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;
            client
                .add_to_library(&song_ids, &album_ids, &playlist_ids)
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Create a new library playlist and upsert it into the local SQLite cache.
    pub fn create_playlist(
        &self,
        name: String,
        description: Option<String>,
        tracks: Vec<am_api::PlaylistTrackInput>,
    ) -> oneshot::Receiver<Result<am_api::Playlist, String>> {
        let client = self.client();
        let cache = Arc::clone(&self.cache);
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;
            let playlist = client
                .create_playlist(&name, description.as_deref(), &tracks)
                .await
                .map_err(|err| err.to_string())?;
            {
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(cache) = guard.as_mut() {
                    let _ = cache.upsert_playlists(std::slice::from_ref(&playlist));
                }
            }
            Ok(playlist)
        })
    }

    /// Append one or more tracks to an existing library playlist.
    pub fn add_tracks_to_playlist(
        &self,
        playlist_id: String,
        tracks: Vec<am_api::PlaylistTrackInput>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let client = self.client();
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;
            client
                .add_tracks_to_playlist(&playlist_id, &tracks)
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Fetch similar songs from Apple Music for Autoplay (radio station + similar artists).
    pub fn fetch_autoplay_songs(
        &self,
        seed_song_id: Option<String>,
        seed_artist: String,
        limit: u32,
    ) -> oneshot::Receiver<Result<Vec<am_api::Song>, String>> {
        let client = self.client();
        let storefront = self.storefront();
        self.dispatch(async move {
            let client = client.ok_or_else(|| "not authenticated".to_string())?;
            client
                .get_autoplay_songs(&storefront, seed_song_id.as_deref(), &seed_artist, limit)
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Fetch Apple Music editorial description and release/genre tagline for an album or playlist.
    pub fn collection_details(
        &self,
        card: MediaCard,
    ) -> oneshot::Receiver<Result<(Option<String>, Option<String>), String>> {
        let client = self.client();
        let storefront = self.storefront();
        self.dispatch(async move {
            let Some(client) = client else {
                return Ok((None, None));
            };
            match card.kind {
                CardKind::Album => {
                    let album = if card.is_library {
                        client
                            .get_library_album_catalog(&card.id)
                            .await
                            .ok()
                            .flatten()
                    } else {
                        client
                            .get_catalog_album(&storefront, &card.id)
                            .await
                            .ok()
                            .flatten()
                    };
                    if let Some(album) = album {
                        let desc = album
                            .attributes
                            .editorial_notes
                            .as_ref()
                            .and_then(|n| n.short.as_deref().or(n.standard.as_deref()))
                            .map(clean_editorial_text)
                            .filter(|s| !s.is_empty());
                        let mut parts = Vec::new();
                        if let Some(genre) = album
                            .attributes
                            .genre_names
                            .iter()
                            .find(|g| !g.eq_ignore_ascii_case("music"))
                            .or_else(|| album.attributes.genre_names.first())
                        {
                            parts.push(genre.to_uppercase());
                        }
                        if let Some(date) = album.attributes.release_date.as_deref()
                            && let Some(year) = date.get(..4)
                        {
                            parts.push(year.to_string());
                        }
                        let tagline = (!parts.is_empty()).then(|| parts.join(" \u{00b7} "));
                        Ok((desc, tagline))
                    } else {
                        Ok((None, None))
                    }
                }
                CardKind::Playlist => {
                    let pl = if card.is_library {
                        client.get_library_playlist(&card.id).await.ok().flatten()
                    } else {
                        client
                            .get_catalog_playlist(&storefront, &card.id)
                            .await
                            .ok()
                            .flatten()
                    };
                    let desc = pl
                        .and_then(|p| p.attributes.description)
                        .and_then(|n| n.short.or(n.standard))
                        .map(|s| clean_editorial_text(&s))
                        .filter(|s| !s.is_empty());
                    Ok((desc, None))
                }
                CardKind::Artist => Ok((None, None)),
            }
        })
    }

    // ---- live Apple Music data ------------------------------------------

    /// Search the Apple Music catalog (`/v1/catalog/{storefront}/search`).
    pub fn search_catalog(
        &self,
        query: impl Into<String>,
        limit: u32,
    ) -> oneshot::Receiver<Result<SearchSnapshot, String>> {
        let query = query.into();
        let client = self.client();
        let storefront = self.storefront();
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;
            let results = client
                .search_catalog(&storefront, &query, &SEARCH_TYPES, Some(limit), None)
                .await
                .map_err(|err| err.to_string())?;
            Ok(SearchSnapshot {
                query,
                songs: results.songs.map(|list| list.data).unwrap_or_default(),
                albums: results.albums.map(|list| list.data).unwrap_or_default(),
                artists: results.artists.map(|list| list.data).unwrap_or_default(),
                playlists: results.playlists.map(|list| list.data).unwrap_or_default(),
            })
        })
    }

    /// Pull the user's library into SQLite and return the fresh snapshot.
    pub fn sync_library(&self) -> oneshot::Receiver<Result<LibrarySyncReport, String>> {
        let client = self.client();
        let cache = Arc::clone(&self.cache);
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;

            let mut songs = Vec::new();
            let mut albums = Vec::new();
            let mut artists = Vec::new();
            let mut playlists = Vec::new();
            let mut first_err: Option<String> = None;

            match client.get_library_songs(Some(SYNC_LIMIT), None).await {
                Ok(resp) => songs = resp.data,
                Err(err) => {
                    warn!(%err, "failed to sync library songs");
                    first_err.get_or_insert_with(|| err.to_string());
                }
            }
            match client.get_library_albums(Some(SYNC_LIMIT), None).await {
                Ok(resp) => albums = resp.data,
                Err(err) => {
                    warn!(%err, "failed to sync library albums");
                    first_err.get_or_insert_with(|| err.to_string());
                }
            }
            match client.get_library_artists(Some(SYNC_LIMIT), None).await {
                Ok(resp) => artists = resp.data,
                Err(err) => {
                    warn!(%err, "failed to sync library artists");
                    first_err.get_or_insert_with(|| err.to_string());
                }
            }
            match client.get_library_playlists(Some(SYNC_LIMIT), None).await {
                Ok(resp) => playlists = resp.data,
                Err(err) => {
                    warn!(%err, "failed to sync library playlists");
                    first_err.get_or_insert_with(|| err.to_string());
                }
            }

            if songs.is_empty()
                && albums.is_empty()
                && artists.is_empty()
                && playlists.is_empty()
                && let Some(err) = first_err
            {
                return Err(err);
            }

            {
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(cache) = guard.as_mut() {
                    if !songs.is_empty() {
                        let _ = cache.upsert_songs(&songs);
                    }
                    if !albums.is_empty() {
                        let _ = cache.upsert_albums(&albums);
                    }
                    if !artists.is_empty() {
                        let _ = cache.upsert_artists(&artists);
                    }
                    if !playlists.is_empty() {
                        let _ = cache.upsert_playlists(&playlists);
                    }
                }
            }

            Ok(LibrarySyncReport {
                songs: songs.len(),
                albums: albums.len(),
                artists: artists.len(),
                playlists: playlists.len(),
                snapshot: LibrarySnapshot {
                    songs,
                    albums,
                    artists,
                    playlists,
                },
            })
        })
    }

    /// Recently played + heavy rotation, as cards for the Home screen.
    pub fn home_feed(&self) -> oneshot::Receiver<Result<Vec<MediaCard>, String>> {
        let client = self.client();
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;

            let mut cards = Vec::new();
            let mut seen = Vec::new();
            let mut last_err: Option<String> = None;
            // Apple Music caps `/v1/me/recent/played` and `/v1/me/history/heavy-rotation` at 10.
            for fetched in [
                client.get_recently_played(Some(10), None).await,
                client.get_heavy_rotation(Some(10), None).await,
            ] {
                match fetched {
                    Ok(list) => {
                        for item in list.data {
                            if seen.contains(&item.id) {
                                continue;
                            }
                            seen.push(item.id.clone());
                            cards.push(card_from_media_item(&item));
                        }
                    }
                    Err(err) => {
                        warn!(%err, "failed to fetch home feed section");
                        last_err = Some(err.to_string());
                    }
                }
            }
            if cards.is_empty()
                && let Some(err) = last_err
            {
                return Err(err);
            }
            Ok(cards)
        })
    }

    /// Synced TTML lyrics for the active track.
    pub fn lyrics(
        &self,
        track: TrackRef,
    ) -> oneshot::Receiver<Result<Option<SyncedLyrics>, String>> {
        let client = self.client();
        let storefront = self.storefront();
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;
            client
                .get_song_lyrics(&storefront, &track.track_id)
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Fetch the ordered tracks for an Album, Playlist, or Artist card from Apple Music.
    pub fn collection_tracks(
        &self,
        card: MediaCard,
    ) -> oneshot::Receiver<Result<Vec<am_api::Song>, String>> {
        let client = self.client();
        let storefront = self.storefront();
        self.dispatch(async move {
            let client = client.ok_or_else(|| {
                "not authenticated — save your Music-User-Token in Settings".to_string()
            })?;

            let tracks = match card.kind {
                CardKind::Album => {
                    if card.is_library || card.id.starts_with("l.") {
                        client
                            .get_library_album_tracks(&card.id, Some(100), None)
                            .await
                            .map_err(|err| err.to_string())?
                            .data
                    } else {
                        client
                            .get_catalog_album_tracks(&storefront, &card.id, Some(100), None)
                            .await
                            .map_err(|err| err.to_string())?
                            .data
                    }
                }
                CardKind::Playlist => {
                    if card.is_library || card.id.starts_with("p.") {
                        client
                            .get_library_playlist_tracks(&card.id, Some(100), None)
                            .await
                            .map_err(|err| err.to_string())?
                            .data
                    } else {
                        client
                            .get_catalog_playlist_tracks(&storefront, &card.id, Some(100), None)
                            .await
                            .map_err(|err| err.to_string())?
                            .data
                    }
                }
                CardKind::Artist => {
                    if card.is_library || card.id.starts_with("r.") {
                        let albums = client
                            .get_library_artist_albums(&card.id, Some(10), None)
                            .await
                            .map_err(|err| err.to_string())?
                            .data;
                        let mut all = Vec::new();
                        for album in albums {
                            if let Ok(list) =
                                client.get_library_album_tracks(&album.id, Some(100), None).await
                            {
                                all.extend(list.data);
                            }
                        }
                        all
                    } else {
                        client
                            .get_catalog_artist_top_songs(&storefront, &card.id, Some(25))
                            .await
                            .map_err(|err| err.to_string())?
                            .data
                    }
                }
            };

            Ok(tracks)
        })
    }

    /// Download (or reuse) a `size x size` artwork thumbnail on disk.
    pub fn fetch_artwork(
        &self,
        artwork: Artwork,
        size: u32,
    ) -> oneshot::Receiver<Result<PathBuf, String>> {
        let cache = self.artwork.clone();
        let sem = Arc::clone(&self.artwork_sem);
        let http = self.http.clone();
        self.dispatch(async move {
            let cache = cache.ok_or_else(|| "artwork cache is unavailable".to_string())?;
            let url = artwork.square_url(size);
            if let Some(path) = cache.get_cached(&url) {
                return Ok(path);
            }
            let _permit = sem
                .acquire_owned()
                .await
                .map_err(|err| err.to_string())?;
            cache
                .fetch_or_cached(&http, &artwork, size)
                .await
                .map_err(|err| err.to_string())
        })
    }

    // ---- hot reload ------------------------------------------------------

    /// Persist new credentials and rebuild the backend, API client, and
    /// controller without restarting the app.
    ///
    /// `developer_token` may be `None`, in which case the stored token is reused
    /// or the public web token is fetched. `cdm_path` overrides
    /// `config.cdm_path` for this reload.
    pub fn save_and_reload(
        &self,
        music_user_token: impl Into<String>,
        developer_token: Option<String>,
        cdm_path: Option<PathBuf>,
    ) -> oneshot::Receiver<Result<ReloadOutcome, String>> {
        let events = self.events.clone();
        let store = self.token_store();
        let runtime_handle = self.runtime.handle().clone();
        let config = self.config();
        let existing_dev = self
            .tokens()
            .map(|tokens| tokens.developer_token)
            .filter(|token| !token.trim().is_empty());
        let music_user_token = music_user_token.into();

        self.dispatch(async move {
            let music_user_token = music_user_token.trim().to_string();
            if music_user_token.is_empty() {
                return Err("Music-User-Token is empty".to_string());
            }

            // Refresh the public web developer JWT on every save: the stored one
            // expires, and a stale token would keep failing with 401s.
            let developer_token = match developer_token
                .map(|token| token.trim().to_string())
                .filter(|token| !token.is_empty())
            {
                Some(token) => token,
                None => match fetch_web_developer_token().await {
                    Ok(token) => token,
                    Err(err) => existing_dev.ok_or_else(|| {
                        format!("could not fetch the public web developer token: {err}")
                    })?,
                },
            };

            let tokens = TokenPair::new(developer_token, Some(music_user_token));
            tokens.validate().map_err(|err| err.to_string())?;
            if let Some(store) = store.as_ref() {
                store
                    .save(&tokens)
                    .map_err(|err| format!("could not save tokens: {err}"))?;
            }

            let mut config = config;
            if cdm_path.is_some() {
                config.cdm_path = cdm_path.clone();
            }
            let cdm = probe_cdm(&config);
            let status = select_backend(config.backend, true, true, cdm.ok());

            let backend = build_backend(&status, Some(&tokens));
            let controller = {
                let _enter = runtime_handle.enter();
                Arc::new(PlaybackController::new(backend, events))
            };

            let client = AppleMusicClient::with_tokens(tokens.clone()).ok();
            let storefront = match client.as_ref() {
                Some(client) => client
                    .get_user_storefront()
                    .await
                    .ok()
                    .map(|storefront| storefront.id),
                None => None,
            };

            Ok(ReloadOutcome {
                controller,
                status,
                client,
                tokens,
                storefront,
            })
        })
    }

    /// Apply a completed hot reload: swap the controller, status, and client.
    pub fn apply_reload(&self, outcome: ReloadOutcome) {
        let previous = self.controller.replace(outcome.controller);
        *self.status.write().unwrap_or_else(|e| e.into_inner()) = outcome.status;
        *self.tokens.write().unwrap_or_else(|e| e.into_inner()) = Some(outcome.tokens);
        *self.client.write().unwrap_or_else(|e| e.into_inner()) = outcome.client;
        if let Some(storefront) = outcome.storefront {
            self.set_storefront(storefront);
        }

        // The old backend owns an audio device (or a CDM session); retire it off
        // the GUI thread.
        self.runtime.spawn(async move {
            if let Err(err) = previous.shutdown().await {
                debug!(%err, "failed to shut down the replaced playback backend");
            }
        });
    }

    /// Stop playback and release D-Bus/local resources.
    pub fn shutdown(&self) {
        let controller = self.controller();
        self.runtime.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(2), controller.shutdown()).await;
        });
        if let Some(mpris) = self.mpris.as_ref() {
            self.runtime.block_on(async {
                let _ = tokio::time::timeout(Duration::from_secs(2), mpris.shutdown()).await;
            });
        }
        if let Some(bridge) = self.bridge.lock().unwrap_or_else(|e| e.into_inner()).take() {
            bridge.abort();
        }
    }
}

impl Drop for AppRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Build the backend described by `status`.
fn build_backend(status: &BackendStatus, tokens: Option<&TokenPair>) -> Arc<dyn PlaybackBackend> {
    let BackendStatus::CdmNative { cdm_path } = status else {
        return Arc::new(MockBackend::new());
    };
    let Some(tokens) = tokens else {
        return Arc::new(MockBackend::new());
    };
    let Some(music_user_token) = tokens
        .music_user_token
        .clone()
        .filter(|token| !token.trim().is_empty())
    else {
        return Arc::new(MockBackend::new());
    };

    // Apple's own Widevine license exchange, driven by the web playback API.
    let (resolver, license_client) =
        apple_playback_pair(tokens.developer_token.clone(), music_user_token);
    let factory = WidevineCdmFactory::new(Some(cdm_path.clone()), Arc::new(license_client));
    let fetcher = Fetcher::new().with_drm_provider(Arc::new(factory));

    Arc::new(
        NativeBackend::builder()
            .resolver(resolver)
            .fetcher(fetcher)
            .build(),
    )
}

/// Map D-Bus commands onto the live [`PlaybackController`].
async fn run_command_bridge(commands: CommandReceiver, controller: ControllerHandle) {
    let mut commands = commands;
    while let Some(command) = commands.recv().await {
        let controller = controller.get();
        apply_mpris_command(&controller, command).await;
    }
    debug!("MPRIS2 command bridge stopped");
}

/// Apply a single [`MprisCommand`] to `controller`.
pub async fn apply_mpris_command(controller: &PlaybackController, command: MprisCommand) {
    match command {
        MprisCommand::Play => {
            let status = controller.snapshot().await.status;
            let result = match status {
                am_core::PlaybackStatus::Paused => controller.resume().await,
                am_core::PlaybackStatus::Stopped => controller.play_current().await.map(|_| ()),
                _ => Ok(()),
            };
            if let Err(err) = result {
                warn!(%err, "MPRIS2 Play failed");
            }
        }
        MprisCommand::Pause => log_error("Pause", controller.pause().await),
        MprisCommand::PlayPause => log_error("PlayPause", controller.toggle_play_pause().await),
        MprisCommand::Stop => {
            log_error("Stop", controller.pause().await);
            log_error("Stop", controller.seek(0).await);
        }
        MprisCommand::Next => log_error("Next", controller.next().await.map(|_| ())),
        MprisCommand::Previous => log_error("Previous", controller.previous().await.map(|_| ())),
        MprisCommand::SeekOffsetUs(offset_us) => {
            let position_ms = controller.snapshot().await.position_ms;
            let target = (position_ms as i64 + offset_us / 1_000).max(0) as u64;
            log_error("Seek", controller.seek(target).await);
        }
        MprisCommand::SetPositionUs(position_us) => {
            log_error("SetPosition", controller.seek(position_us / 1_000).await);
        }
        MprisCommand::SetVolume(volume) => {
            log_error("SetVolume", controller.set_volume(volume as f32).await);
        }
        MprisCommand::SetLoopStatus(mode) => {
            log_error("SetLoopStatus", controller.set_repeat(mode).await);
        }
        MprisCommand::SetShuffle(enabled) => {
            log_error("SetShuffle", controller.set_shuffle(enabled).await);
        }
        // Window actions belong to the GUI thread; the window is the only surface
        // this process exposes, so raising it is unnecessary and quitting from a
        // remote client would discard unsaved playback state.
        MprisCommand::Raise | MprisCommand::Quit => {
            debug!(?command, "ignoring MPRIS2 window command");
        }
    }
}

fn log_error<T>(action: &str, result: am_core::Result<T>) {
    if let Err(err) = result {
        warn!(action, %err, "MPRIS2 command failed");
    }
}

/// Build a Home feed card from a generic `MediaItem`.
fn card_from_media_item(item: &MediaItem) -> MediaCard {
    let kind = match item.resource_type.as_str() {
        "playlists" | "library-playlists" => CardKind::Playlist,
        "artists" | "library-artists" => CardKind::Artist,
        _ => CardKind::Album,
    };
    let artwork = item.attributes.get("artwork");
    let url = artwork
        .and_then(|artwork| artwork.get("url"))
        .and_then(|url| url.as_str())
        .map(str::to_string);
    let seed = artwork
        .and_then(|artwork| artwork.get("bgColor"))
        .and_then(|color| color.as_str())
        .and_then(crate::theme::Rgb8::from_hex)
        .unwrap_or(crate::theme::DEFAULT_SEED);

    MediaCard {
        id: item.id.clone(),
        title: item.name().unwrap_or("Unknown").to_string(),
        subtitle: item.artist_name().unwrap_or("Apple Music").to_string(),
        kind,
        is_library: item.resource_type.starts_with("library-")
            || item.id.starts_with("l.")
            || item.id.starts_with("p.")
            || item.id.starts_with("r."),
        seed,
        artwork: url,
    }
}

/// Extracted helpers used by the sync/report path in tests.
/// Strip lightweight HTML tags & common entities from Apple Music editorial notes.
pub(crate) fn clean_editorial_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Rgb8;
    use am_core::PlaybackStatus;

    #[test]
    fn cdm_backend_requires_credentials_and_a_cdm() {
        let cdm = PathBuf::from("/usr/lib/chromium/libwidevinecdm.so");

        assert_eq!(
            select_backend(BackendKind::Cdm, true, true, Some(cdm.clone())),
            BackendStatus::CdmNative { cdm_path: cdm }
        );

        let no_user = select_backend(BackendKind::Cdm, false, true, discovered_cdm_path());
        assert!(no_user.is_fallback());
        assert!(
            no_user
                .fallback_reason()
                .unwrap()
                .contains("Music-User-Token")
        );

        let no_dev = select_backend(BackendKind::Cdm, true, false, Some(PathBuf::from("/x")));
        assert!(
            no_dev
                .fallback_reason()
                .unwrap()
                .contains("developer token")
        );

        let no_cdm = select_backend(BackendKind::Cdm, true, true, None);
        assert!(
            no_cdm
                .fallback_reason()
                .unwrap()
                .contains("libwidevinecdm.so")
        );
    }

    #[test]
    fn non_cdm_backends_fall_back_with_a_reason() {
        for kind in [
            BackendKind::Mock,
            BackendKind::Native,
            BackendKind::MusicKit,
        ] {
            let status = select_backend(kind, true, true, Some(PathBuf::from("/x")));
            assert!(status.is_fallback(), "{kind:?} should not be live");
            assert!(!status.detail().is_empty());
        }
    }

    #[test]
    fn backend_status_labels_are_user_facing() {
        let live = BackendStatus::CdmNative {
            cdm_path: PathBuf::from("/opt/google/chrome/libwidevinecdm.so"),
        };
        assert_eq!(live.headline(), "CDM Native");
        assert!(live.detail().contains("libwidevinecdm.so"));
        assert_eq!(
            live.cdm_path(),
            Some(Path::new("/opt/google/chrome/libwidevinecdm.so"))
        );
        assert_eq!(live.fallback_reason(), None);

        let mock = BackendStatus::MockFallback {
            reason: "no tokens".into(),
        };
        assert_eq!(mock.headline(), "Mock Fallback");
        assert_eq!(mock.detail(), "no tokens");
        assert_eq!(mock.cdm_path(), None);
        assert_eq!(mock.fallback_reason(), Some("no tokens"));
    }

    #[test]
    fn artwork_map_maps_urls_to_local_files() {
        let mut artwork = ArtworkMap::new();
        assert!(artwork.is_empty());
        assert!(artwork.path("https://example.test/300x300bb.jpg").is_none());

        assert!(artwork.insert(
            "https://example.test/300x300bb.jpg",
            PathBuf::from("/tmp/aaaa.jpg")
        ));
        // Re-inserting the same URL is not a new entry.
        assert!(!artwork.insert(
            "https://example.test/300x300bb.jpg",
            PathBuf::from("/tmp/bbbb.jpg")
        ));

        assert!(artwork.contains("https://example.test/300x300bb.jpg"));
        assert_eq!(artwork.len(), 1);
        assert_eq!(
            artwork.path("https://example.test/300x300bb.jpg"),
            Some(PathBuf::from("/tmp/bbbb.jpg"))
        );
    }

    #[test]
    fn media_items_become_feed_cards() {
        let mut attributes = HashMap::new();
        attributes.insert("name".to_string(), serde_json::json!("Neon Bloom"));
        attributes.insert("artistName".to_string(), serde_json::json!("Nova Hart"));
        attributes.insert(
            "artwork".to_string(),
            serde_json::json!({
                "url": "https://example.test/art/{w}x{h}bb.jpg",
                "bgColor": "#5B2C8D",
            }),
        );
        let item = MediaItem {
            id: "a1".into(),
            resource_type: "albums".into(),
            href: None,
            attributes,
        };

        let card = card_from_media_item(&item);
        assert_eq!(card.id, "a1");
        assert_eq!(card.title, "Neon Bloom");
        assert_eq!(card.subtitle, "Nova Hart");
        assert_eq!(card.kind, CardKind::Album);
        assert_eq!(card.seed, Rgb8::from_hex("#5B2C8D").unwrap());
        assert_eq!(
            card.artwork.as_deref(),
            Some("https://example.test/art/{w}x{h}bb.jpg")
        );

        // Missing metadata never panics.
        let bare = MediaItem {
            id: "x".into(),
            resource_type: "songs".into(),
            href: None,
            attributes: HashMap::new(),
        };
        let card = card_from_media_item(&bare);
        assert_eq!(card.title, "Unknown");
        assert_eq!(card.subtitle, "Apple Music");
        assert_eq!(card.artwork, None);
        assert_eq!(card.seed, crate::theme::DEFAULT_SEED);
    }

    #[tokio::test]
    async fn mpris_commands_drive_the_controller() {
        let bus = EventBus::default();
        let controller = Arc::new(PlaybackController::new(
            Arc::new(MockBackend::new()),
            bus.clone(),
        ));
        let mut events = bus.subscribe();

        apply_mpris_command(&controller, MprisCommand::SetVolume(0.35)).await;
        assert_eq!(controller.snapshot().await.volume, 0.35);

        apply_mpris_command(&controller, MprisCommand::SetShuffle(true)).await;
        assert!(controller.snapshot().await.shuffle);

        apply_mpris_command(&controller, MprisCommand::SetLoopStatus(RepeatMode::All)).await;
        assert_eq!(controller.snapshot().await.repeat, RepeatMode::All);

        // Window-only commands are ignored, not applied.
        apply_mpris_command(&controller, MprisCommand::Quit).await;
        assert_eq!(controller.snapshot().await.status, PlaybackStatus::Stopped);

        // Volume changes reach the bus, which is what MPRIS mirrors back.
        let mut saw_volume = false;
        while let Ok(event) = events.try_recv() {
            if event == am_core::AppEvent::VolumeChanged(0.35) {
                saw_volume = true;
            }
        }
        assert!(saw_volume);
    }
}
