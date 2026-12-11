//! Widevine CDM bridge for `apple-music-rs`.
//!
//! This crate plays Widevine-protected Apple Music streams natively — **no
//! browser process of any kind**. It loads the official Widevine CDM library
//! (`libwidevinecdm.so`) that ships with the user's installed Google Chrome or
//! Chromium directly into the player process, speaks CDM interface 11 to it,
//! exchanges licenses with Apple's license server, and decrypts fragmented-MP4
//! samples through the CDM's own `Decrypt` API.
//!
//! # What this is
//!
//! The exact architecture Chromium itself uses, minus the browser: the CDM is
//! a closed-source plugin that generates license requests, holds session keys
//! internally, and decrypts samples on request. This bridge never sees or
//! extracts key material; it only shuttles opaque license messages and
//! ciphertext. Temporary sessions only: nothing is persisted to disk, and
//! playback works with the subscription the user already has.
//!
//! # What this is not
//!
//! Not a DRM circumvention tool. The CDM enforces Apple's license terms, the
//! user must be signed in, and output stays at the quality the license grants
//! (256 kbps AAC for the web tier). Streaming Apple Music through a
//! non-Apple client is against Apple's terms of service; this is a private-use
//! interoperability layer, and it is on the user to comply.
//!
//! # Wiring it up
//!
//! ```no_run
//! use am_backend_cdm::{HttpLicenseClient, WidevineCdmFactory};
//! use am_backend_native::{NativeBackend, StaticResolver, Fetcher};
//! use url::Url;
//!
//! # async fn example() -> Result<(), am_playback::PlaybackError> {
//! let mut resolver = StaticResolver::new();
//! resolver.insert_url("1440833098", "https://example.test/stream.m3u8")?;
//!
//! let transport = HttpLicenseClient::apple_music()
//!     .header("Music-User-Token", "<user token>");
//! let factory = WidevineCdmFactory::new(None, std::sync::Arc::new(transport));
//!
//! let fetcher = Fetcher::new().with_drm_provider(std::sync::Arc::new(factory));
//! let backend = NativeBackend::builder()
//!     .resolver(resolver)
//!     .fetcher(fetcher)
//!     .build();
//! # Ok(())
//! # }
//! ```
//!
//! With that, `NativeBackend` plays unencrypted, `AES-128`, and Widevine
//! streams; FairPlay-only streams still fail with a clear
//! [`NativeError::ProtectedStream`](am_backend_native::NativeError::ProtectedStream)
//! (FairPlay has no Linux CDM to bridge).
//!
//! # Finding the CDM
//!
//! [`CdmEngine::find`] probes `AM_CDM_PATH`, the standard Google Chrome and
//! Chromium install locations (deb/rpm, Arch, snap, flatpak), and Chrome's
//! component-updater profile directory. Pass an explicit path to
//! [`WidevineCdmFactory::new`] to pin one.
//!
//! # Layout
//!
//! | Module | Responsibility |
//! | --- | --- |
//! | [`cdm`] | CDM interface 11 ABI types and vtables |
//! | [`engine`] | library discovery/loading, instance creation, callbacks |
//! | [`session`] | session lifecycle and license exchange |
//! | [`license`] | HTTP license transport |
//! | [`mp4`] | fragmented-MP4 parsing and in-place sample decryption |
//! | [`cipher`] | the `SegmentCipher` / `DrmCipherProvider` glue |

pub mod apple;
pub mod cdm;
pub mod cipher;
pub mod engine;
pub mod error;
pub mod license;
pub mod mp4;
pub mod session;

pub use apple::{
    apple_playback_pair, AppleLicenseClient, ApplePlaybackContext, AppleWebPlaybackResolver,
    APPLE_MUSIC_WEB_PLAYBACK_URL,
};
pub use cipher::{
    init_data_from_key, WidevineCdmCipher, WidevineCdmFactory, WIDEVINE_KEYFORMAT,
};
pub use engine::{default_cdm_paths, CdmEngine, SessionCallback};
pub use error::{CdmError, Result};
pub use license::{HttpLicenseClient, APPLE_MUSIC_LICENSE_URL};
pub use session::{LicenseTransport, WidevineSession};

use std::sync::Arc;

/// Open and initialize a CDM engine: from `path` when given, otherwise by
/// probing the system ([`CdmEngine::find`]).
pub fn open_engine(path: Option<&std::path::Path>) -> Result<Arc<CdmEngine>> {
    let engine = match path {
        Some(path) => CdmEngine::open(path)?,
        None => CdmEngine::find()?,
    };
    engine.initialize()?;
    Ok(Arc::new(engine))
}
