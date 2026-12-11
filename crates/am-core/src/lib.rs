//! Core application state: config/token storage, SQLite library cache,
//! artwork disk cache, deterministic queue state machine, and async event bus.

pub mod artwork;
pub mod cache;
pub mod config;
pub mod controller;
pub mod error;
pub mod events;
pub mod queue;
pub mod sync;

pub use artwork::ArtworkCache;
pub use cache::{CacheStats, LibraryCache};
pub use config::{
    AppConfig, AppPaths, AuthMode, BackendKind, ChainedTokenStore, ENV_DEVELOPER_TOKEN,
    ENV_MUSIC_USER_TOKEN, EnvTokenStore, FileTokenStore, TokenStore,
};
pub use controller::{PlaybackController, PlaybackSnapshot};
pub use error::{CoreError, Result};
pub use events::{AppEvent, EventBus};
pub use queue::{PlaybackStatus, QueueItem, QueueManager, RepeatMode};
pub use sync::{SyncSummary, sync_albums, sync_all, sync_artists, sync_playlists, sync_songs};
