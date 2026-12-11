//! Native Rust playback backend for `apple-music-rs`.
//!
//! This crate implements [`am_playback::PlaybackBackend`] without a browser, a
//! CDM helper, or an external audio daemon. The whole pipeline is Rust:
//!
//! ```text
//! StreamResolver -> HLS manifest -> segment fetch -> EXT-X-KEY decrypt
//!                -> symphonia demux -> symphonia decode (AAC/ALAC/MP3/PCM)
//!                -> cpal output (PipeWire / ALSA)
//! ```
//!
//! # What "fully Rust" covers, and where DRM sits
//!
//! Everything above is pure Rust, including HLS `METHOD=AES-128` segment
//! decryption. What it cannot do is Apple's `SAMPLE-AES` content protection:
//! FairPlay and Widevine both require a closed-source CDM, and no Rust
//! implementation exists.
//!
//! The split is deliberate and checked at three points:
//!
//! * [`hls::Key::is_playable`] classifies each `EXT-X-KEY` by `METHOD` *and*
//!   `KEYFORMAT`, so a key is only considered decryptable when it is `NONE`, or
//!   `AES-128` in the `identity` key format. `com.apple.streamingkeydelivery`
//!   (FairPlay), the Widevine UUID, and `com.microsoft.playready` are DRM.
//! * [`hls::Segment::keys`] keeps *every* key in effect per key format, as RFC
//!   8216 requires, so a stream offering both an `AES-128` fallback and a DRM key
//!   is played through the fallback rather than rejected.
//! * [`pipeline::play_source`] refuses a DRM-only stream before fetching a single
//!   segment, returning [`NativeError::ProtectedStream`] naming the system. No
//!   undecrypted ciphertext ever reaches the decoder or the audio device.
//!
//! Bridging a CDM is a [`cipher::DrmCipherProvider`] away: implement it (see
//! `am-backend-cdm` for the Widevine bridge) and register it on the fetcher
//! with `Fetcher::with_drm_provider`; the rest of the pipeline is unchanged.
//! Note that decrypting Apple Music streams this way is subject to Apple's
//! terms of service; this crate provides the seam, not a circumvention.
//!
//! In practice this backend plays:
//!
//! * local or user-hosted `m4a`/`mp4`/`mp3`/`flac`/`wav` files ([`source`]);
//! * unencrypted or `AES-128` HLS streams, including Apple-style single-file
//!   playlists that use byte ranges;
//! * any DRM'd stream once a `SegmentCipher` bridging a CDM is supplied.
//!
//! # Layout
//!
//! | Module | Responsibility |
//! | --- | --- |
//! | [`hls`] | `.m3u8` parsing: variants, segments, keys, init sections, byte ranges |
//! | [`cipher`] | segment decryption and the DRM extension point |
//! | [`source`] | [`source::StreamResolver`] and [`source::MediaSource`] |
//! | [`fetch`] | HTTP/file access to playlists, keys, and segments |
//! | [`decode`] | `symphonia` demux and decode to interleaved `f32` PCM |
//! | [`pcm`] | bounded PCM queue between the decoder and the device |
//! | [`sink`] | [`sink::AudioSink`], `cpal` device output, and a recording sink |
//! | [`pipeline`] | prefetch + decode + seek orchestration |
//! | [`backend`] | [`NativeBackend`], the `PlaybackBackend` implementation |
//!
//! # Example
//!
//! ```no_run
//! use am_backend_native::{NativeBackend, StaticResolver};
//!
//! # fn main() -> Result<(), am_playback::PlaybackError> {
//! let mut resolver = StaticResolver::new();
//! resolver
//!     .insert_url("1440833098", "https://example.test/stream/index.m3u8")
//!     .map_err(|err| am_playback::PlaybackError::Backend(err.to_string()))?;
//!
//! let backend = NativeBackend::builder().resolver(resolver).build();
//! # let _ = backend;
//! # Ok(())
//! # }
//! ```

pub mod backend;
pub mod cancel;
pub mod cipher;
pub mod decode;
pub mod error;
pub mod fetch;
pub mod hls;
pub mod pcm;
pub mod pipeline;
pub mod sink;
pub mod source;
pub mod state;

pub use backend::{NativeBackend, NativeBackendBuilder, local_file_backend};
pub use cancel::CancelToken;
pub use cipher::{
    Aes128CbcCipher, DrmCipherProvider, IdentityCipher, SegmentCipher, SegmentContext,
    UnsupportedCipher,
};
pub use decode::{MediaDecoder, PcmChunk};
pub use error::{NativeError, Result};
pub use fetch::Fetcher;
pub use hls::{
    ByteRange, EncryptionMethod, InitSection, Key, MasterPlaylist, MediaPlaylist, Playlist, Segment,
    Variant,
};
pub use pcm::PcmQueue;
pub use pipeline::{PipelineContext, play_source};
pub use sink::{AudioSink, RecordingSink, SinkFormat};
pub use source::{ChainResolver, MediaSource, StaticResolver, StreamResolver};
pub use state::PlaybackState;

#[cfg(feature = "audio-output")]
pub use sink::CpalSink;
