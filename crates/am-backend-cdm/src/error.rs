//! Errors produced by the CDM bridge.

use am_backend_native::NativeError;
use thiserror::Error;

/// Failures that can occur while loading a CDM or driving a session.
#[derive(Debug, Error)]
pub enum CdmError {
    /// No CDM library was found on disk.
    #[error(
        "no Widevine CDM library found; install Google Chrome or Chromium, or point \
         `cdm_path` (or the AM_CDM_PATH environment variable) at libwidevinecdm.so"
    )]
    NotFound,

    /// The CDM library could not be loaded or lacks the expected symbols.
    #[error("failed to load CDM library at {path}: {reason}")]
    Load {
        path: String,
        reason: String,
    },

    /// The loaded library does not support the CDM interface version we speak.
    #[error("CDM at {path} rejected interface version {version}")]
    UnsupportedVersion {
        path: String,
        version: i32,
    },

    /// A CDM call failed.
    #[error("CDM error: {0}")]
    Cdm(String),

    /// A session promise was rejected by the CDM.
    #[error(
        "CDM rejected a session operation (EME error {error}, system code {system_code})"
    )]
    Rejected {
        /// `cdm::Exception` value.
        error: u32,
        system_code: u32,
    },

    /// The CDM never produced an expected callback in time.
    #[error("timed out waiting for the CDM: {0}")]
    Timeout(String),

    /// The license server returned an unusable response.
    #[error("license request failed: {0}")]
    License(String),

    /// The stream's fMP4 layout is not something this bridge handles.
    #[error("unsupported fragmented MP4 layout: {0}")]
    Mp4(String),
}

impl From<CdmError> for NativeError {
    fn from(err: CdmError) -> Self {
        NativeError::Crypto(err.to_string())
    }
}

/// Result alias for CDM bridge operations.
pub type Result<T> = std::result::Result<T, CdmError>;
