//! Errors produced by the native playback pipeline.

use am_playback::PlaybackError;
use thiserror::Error;

/// Result alias for native backend operations.
pub type Result<T> = std::result::Result<T, NativeError>;

/// Failures that can occur while resolving, fetching, decrypting, decoding, or
/// rendering a stream.
#[derive(Debug, Error)]
pub enum NativeError {
    /// No source resolver produced a stream for the requested track.
    #[error("no stream source resolved for track {0}")]
    Unresolved(String),

    /// The HLS playlist was malformed or used an unsupported feature.
    #[error("invalid HLS manifest: {0}")]
    Manifest(String),

    /// An HTTP request for a playlist, key, or segment failed.
    #[error("stream request failed: {0}")]
    Http(#[from] reqwest::Error),

    /// A stream request returned an unusable response.
    #[error("stream transport error: {0}")]
    Transport(String),

    /// A local file could not be read.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// A URL could not be parsed or joined.
    #[error("invalid url '{value}': {reason}")]
    Url { value: String, reason: String },

    /// The stream is protected by a DRM system this crate cannot decrypt.
    #[error(
        "stream is protected by {systems}; decryption requires a content decryption module, \
         so this backend cannot play it — plug in a SegmentCipher that bridges a CDM if you \
         have one"
    )]
    ProtectedStream {
        /// Comma-separated DRM system names, e.g. `FairPlay Streaming`.
        systems: String,
    },

    /// Segment decryption failed (wrong key, corrupt payload, unsupported method).
    #[error("segment decryption failed: {0}")]
    Crypto(String),

    /// Demuxing or decoding produced an error.
    #[error("decode failed: {0}")]
    Decode(String),

    /// Audio device setup or the output callback failed.
    #[error("audio output failed: {0}")]
    Output(String),

    /// The pipeline was cancelled because the track changed, or the backend shut down.
    #[error("playback aborted")]
    Aborted,
}

impl From<NativeError> for PlaybackError {
    fn from(err: NativeError) -> Self {
        match err {
            NativeError::Http(source) => PlaybackError::Transport(source.to_string()),
            NativeError::Transport(message) => PlaybackError::Transport(message),
            NativeError::Output(message) => PlaybackError::Backend(message),
            NativeError::Aborted => PlaybackError::NotReady,
            other => PlaybackError::Backend(other.to_string()),
        }
    }
}
