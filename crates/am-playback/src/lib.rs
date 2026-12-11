//! Pluggable playback backend contract for `apple-music-rs`.
//!
//! All DRM, streaming, browser IPC, and audio output specifics live behind
//! [`PlaybackBackend`]. The rest of the application (`am-core`, `am-mpris`,
//! `am-ui`) depends only on this crate.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::broadcast;

/// Errors returned by a [`PlaybackBackend`] implementation.
#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error("playback backend is not initialized or has been shut down")]
    NotReady,

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("backend communication error: {0}")]
    Transport(String),

    #[error("playback failed: {0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, PlaybackError>;

/// Reference to a playable Apple Music track (catalog or user library).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackRef {
    /// Apple Music track identifier (e.g. `"1440833098"` or `"i.abc123"`).
    pub track_id: String,
    /// Storefront ISO country code (e.g. `"us"`, `"pl"`).
    pub storefront: String,
    /// Whether `track_id` refers to a library song (`i.*`) rather than a catalog song.
    #[serde(default)]
    pub is_library: bool,
}

impl TrackRef {
    /// Create a reference to a catalog track.
    pub fn catalog(track_id: impl Into<String>, storefront: impl Into<String>) -> Self {
        Self {
            track_id: track_id.into(),
            storefront: storefront.into(),
            is_library: false,
        }
    }

    /// Create a reference to a user library track.
    pub fn library(track_id: impl Into<String>, storefront: impl Into<String>) -> Self {
        Self {
            track_id: track_id.into(),
            storefront: storefront.into(),
            is_library: true,
        }
    }
}

/// Asynchronous events emitted by a [`PlaybackBackend`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackEvent {
    /// Audio playback has started or resumed.
    Playing,
    /// Audio playback is paused.
    Paused,
    /// Backend is buffering stream data.
    Buffering,
    /// Current playback position in milliseconds.
    Position(u64),
    /// Buffered/cached duration of the active track in milliseconds.
    Buffered(u64),
    /// The active track reached its natural end.
    TrackEnded,
    /// A playback error occurred.
    Error(String),
}

/// Pluggable audio playback backend trait.
///
/// Implementations may use MusicKit JS in a hidden Chromium process,
/// a native Rust HLS/PipeWire pipeline, local files, or a mock for testing.
#[async_trait]
pub trait PlaybackBackend: Send + Sync {
    /// Start playing the specified track from the beginning.
    async fn play(&self, track: TrackRef) -> Result<()>;

    /// Pause playback if currently playing.
    async fn pause(&self) -> Result<()>;

    /// Resume playback if currently paused.
    async fn resume(&self) -> Result<()>;

    /// Seek to the given position in milliseconds.
    async fn seek(&self, position_ms: u64) -> Result<()>;

    /// Set output volume in the range `0.0..=1.0`.
    async fn set_volume(&self, volume: f32) -> Result<()>;

    /// Subscribe to asynchronous playback events emitted by this backend.
    fn events(&self) -> broadcast::Receiver<PlaybackEvent>;

    /// Hint that `track` is likely to play next so the backend can pre-resolve
    /// manifests, exchange licenses, and warm initial audio segments in the background.
    ///
    /// Default implementation is a no-op.
    async fn prefetch(&self, _track: TrackRef) {}

    /// Gracefully shut down the backend and release any child processes or devices.
    async fn shutdown(&self) -> Result<()>;
}
