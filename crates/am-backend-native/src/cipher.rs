//! Segment decryption.
//!
//! HLS supports transport-level encryption declared by `EXT-X-KEY`. This module
//! implements `METHOD=AES-128`, the only method a native player can handle
//! without a content decryption module, and exposes a [`SegmentCipher`] trait so
//! a DRM provider (Widevine, FairPlay, or a hosted licence service) can supply
//! its own implementation without changing the pipeline.
//!
//! # The DRM boundary
//!
//! Apple Music's real streams are `SAMPLE-AES` encrypted under Widevine or
//! FairPlay, and segment decryption depends on a CDM that has no pure-Rust
//! implementation. [`UnsupportedCipher`] makes that failure explicit at the point
//! where a decryption module would be plugged in, instead of surfacing as
//! corrupt audio downstream.

use crate::error::{NativeError, Result};
use crate::hls::Key;
use std::sync::Arc;
use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::NoPadding, block_padding::Pkcs7};

/// Decryption context for a single segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentContext {
    /// Media sequence number, used as the implicit IV when the playlist omits one.
    pub sequence: u64,
    /// Explicit IV from `EXT-X-KEY`, when present.
    pub iv: Option<[u8; 16]>,
}

impl SegmentContext {
    /// The IV that applies to this segment.
    ///
    /// RFC 8216: use the explicit `IV` attribute when present, otherwise the
    /// segment's media sequence number as a 128-bit big-endian integer.
    pub fn effective_iv(&self) -> [u8; 16] {
        match self.iv {
            Some(iv) => iv,
            None => {
                let mut iv = [0u8; 16];
                iv[8..].copy_from_slice(&self.sequence.to_be_bytes());
                iv
            }
        }
    }
}

/// Decrypts one segment payload.
pub trait SegmentCipher: Send + Sync + std::fmt::Debug {
    /// Short name for logging and error messages.
    fn name(&self) -> &str;

    /// Decrypt `payload`, returning plaintext segment bytes.
    fn decrypt(&self, context: &SegmentContext, payload: &[u8]) -> Result<Vec<u8>>;

    /// Whether `EXT-X-MAP` init sections must pass through
    /// [`SegmentCipher::decrypt_init`] before reaching the decoder.
    ///
    /// Only DRM ciphers need this: an init section for a DRM stream carries
    /// encrypted-sample-entry boxes (`enca`/`sinf`) that a plain demuxer
    /// cannot read. AES-128 init sections are unencrypted, so the default is
    /// `false` and the pipeline pushes init bytes through untouched.
    fn decrypts_init(&self) -> bool {
        false
    }

    /// Transform an init section. Only called when [`SegmentCipher::decrypts_init`]
    /// returns `true`.
    fn decrypt_init(&self, init: &[u8]) -> Result<Vec<u8>> {
        Ok(init.to_vec())
    }
}

/// Builds ciphers for streams this crate cannot decrypt on its own.
///
/// This is the CDM extension point: a provider (for example a Widevine CDM
/// bridge) is registered on the [`Fetcher`](crate::fetch::Fetcher), which
/// consults it whenever a segment carries only DRM keys. The pipeline's
/// DRM pre-check uses [`DrmCipherProvider::handles`] to decide whether a
/// protected stream is worth fetching at all.
#[async_trait::async_trait]
pub trait DrmCipherProvider: Send + Sync {
    /// Whether `key` (a non-playable, DRM-system key) can be serviced here.
    fn handles(&self, key: &Key) -> bool;

    /// Build the cipher for `key`. Called at most once per distinct key
    /// (results are cached by the fetcher), so license exchange happens here.
    async fn build(&self, key: &Key) -> Result<Arc<dyn SegmentCipher>>;
}

/// Pass-through cipher for unencrypted segments (`METHOD=NONE`).
#[derive(Debug, Default, Clone, Copy)]
pub struct IdentityCipher;

impl SegmentCipher for IdentityCipher {
    fn name(&self) -> &str {
        "none"
    }

    fn decrypt(&self, _context: &SegmentContext, payload: &[u8]) -> Result<Vec<u8>> {
        Ok(payload.to_vec())
    }
}

/// AES-128-CBC with PKCS#7 padding, as used by `METHOD=AES-128` HLS streams.
#[derive(Clone)]
pub struct Aes128CbcCipher {
    key: [u8; 16],
}

impl std::fmt::Debug for Aes128CbcCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key material.
        f.debug_struct("Aes128CbcCipher")
            .field("key", &"<redacted>")
            .finish()
    }
}

impl Aes128CbcCipher {
    /// Create a cipher from raw 128-bit key bytes.
    pub fn new(key: &[u8]) -> Result<Self> {
        let key: [u8; 16] = key.try_into().map_err(|_| {
            NativeError::Crypto(format!(
                "AES-128 key must be 16 bytes, got {}",
                key.len()
            ))
        })?;
        Ok(Self { key })
    }
}

impl SegmentCipher for Aes128CbcCipher {
    fn name(&self) -> &str {
        "aes-128-cbc"
    }

    fn decrypt(&self, context: &SegmentContext, payload: &[u8]) -> Result<Vec<u8>> {
        aes128_cbc_decrypt(&self.key, &context.effective_iv(), payload, true)
    }
}

/// Cipher used when the playlist declares a method this crate cannot implement.
///
/// Playback fails with an actionable message rather than decoding garbage.
#[derive(Debug, Clone)]
pub struct UnsupportedCipher {
    /// The method declared by `EXT-X-KEY`.
    pub method: String,
}

impl SegmentCipher for UnsupportedCipher {
    fn name(&self) -> &str {
        &self.method
    }

    fn decrypt(&self, _context: &SegmentContext, _payload: &[u8]) -> Result<Vec<u8>> {
        Err(NativeError::Crypto(format!(
            "segment uses encryption method '{}', which requires a content decryption \
             module; implement a SegmentCipher that delegates to one",
            self.method
        )))
    }
}

/// Decrypt AES-128-CBC data, optionally removing PKCS#7 padding.
fn aes128_cbc_decrypt(
    key: &[u8; 16],
    iv: &[u8; 16],
    payload: &[u8],
    unpad: bool,
) -> Result<Vec<u8>> {
    if payload.is_empty() {
        return Ok(Vec::new());
    }
    if !payload.len().is_multiple_of(16) {
        return Err(NativeError::Crypto(format!(
            "ciphertext length {} is not a multiple of the AES block size",
            payload.len()
        )));
    }

    let buffer = payload.to_vec();
    let decryptor = cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv)
        .map_err(|err| NativeError::Crypto(err.to_string()))?;

    if unpad {
        decryptor
            .decrypt_padded_vec_mut::<Pkcs7>(&buffer)
            .map_err(|err| NativeError::Crypto(err.to_string()))
    } else {
        decryptor
            .decrypt_padded_vec_mut::<NoPadding>(&buffer)
            .map_err(|err| NativeError::Crypto(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::{BlockEncryptMut, KeyIvInit};

    type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

    const NIST_KEY: [u8; 16] = [
        0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f,
        0x3c,
    ];
    const NIST_IV: [u8; 16] = [
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
        0x0f,
    ];

    #[test]
    fn decrypts_nist_sp_800_38a_cbc_vector() {
        // NIST SP 800-38A, F.2.1, first CBC block.
        let ciphertext = [
            0x76, 0x49, 0xab, 0xac, 0x81, 0x19, 0xb2, 0x46, 0xce, 0xe9, 0x8e, 0x9b, 0x12, 0xe9,
            0x19, 0x7d,
        ];
        let plaintext = aes128_cbc_decrypt(&NIST_KEY, &NIST_IV, &ciphertext, false).unwrap();
        assert_eq!(
            plaintext,
            [0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93, 0x17, 0x2a]
        );
    }

    #[test]
    fn round_trips_pkcs7_padded_payload() {
        let plaintext = b"fragmented mp4 segment payload".to_vec();
        let ciphertext = Aes128CbcEnc::new_from_slices(&NIST_KEY, &NIST_IV)
            .unwrap()
            .encrypt_padded_vec_mut::<Pkcs7>(&plaintext);

        assert_eq!(ciphertext.len() % 16, 0);
        assert_ne!(ciphertext, plaintext);

        let cipher = Aes128CbcCipher::new(&NIST_KEY).unwrap();
        let context = SegmentContext {
            sequence: 0,
            iv: Some(NIST_IV),
        };
        assert_eq!(cipher.decrypt(&context, &ciphertext).unwrap(), plaintext);
    }

    #[test]
    fn rejects_bad_key_and_bad_length() {
        assert!(Aes128CbcCipher::new(&[0u8; 8]).is_err());

        let cipher = Aes128CbcCipher::new(&NIST_KEY).unwrap();
        let context = SegmentContext {
            sequence: 0,
            iv: None,
        };
        assert!(cipher.decrypt(&context, &[0u8; 15]).is_err());
    }

    #[test]
    fn derives_iv_from_sequence_when_absent() {
        let context = SegmentContext {
            sequence: 0x0102_0304_0506_0708,
            iv: None,
        };
        assert_eq!(
            context.effective_iv(),
            [0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn identity_and_unsupported_ciphers() {
        let payload = b"plain".to_vec();
        let context = SegmentContext {
            sequence: 3,
            iv: None,
        };

        assert_eq!(
            IdentityCipher.decrypt(&context, &payload).unwrap(),
            payload
        );

        let err = UnsupportedCipher {
            method: "SAMPLE-AES".into(),
        }
        .decrypt(&context, &payload)
        .unwrap_err();
        assert!(err.to_string().contains("content decryption module"));
    }

    #[test]
    fn debug_does_not_leak_key_material() {
        let rendered = format!("{:?}", Aes128CbcCipher::new(&NIST_KEY).unwrap());
        assert!(rendered.contains("redacted"));
        assert!(!rendered.contains("2b7e"));
    }
}
