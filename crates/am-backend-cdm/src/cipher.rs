//! The CDM-backed segment cipher and its factory.
//!
//! [`WidevineCdmCipher`] implements am-backend-native's `SegmentCipher` for
//! Widevine-protected streams: init sections are rewritten for a plain
//! demuxer, segments are decrypted sample-by-sample through the CDM, and no
//! key material ever leaves the CDM.

use crate::engine::CdmEngine;
use crate::error::{CdmError, Result};
use crate::mp4::{decrypt_segment, parse_init_config, unprotect_init, TencConfig};
use crate::session::WidevineSession;
use am_backend_native::cipher::{DrmCipherProvider, SegmentCipher, SegmentContext};
use am_backend_native::hls::Key;
use base64::Engine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// `KEYFORMAT` value that identifies Widevine keys in HLS playlists.
pub const WIDEVINE_KEYFORMAT: &str = "urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed";

/// Extract the Widevine init data (a PSSH box) from an `EXT-X-KEY`.
///
/// Apple serves the key as a `data:text/plain;base64,...` URI whose payload is
/// the PSSH box the CDM expects. If the payload is raw Widevine system data
/// rather than a box, it is wrapped in one, because the CDM requires the
/// container for `InitDataType::Cenc`.
pub fn init_data_from_key(key: &Key) -> Result<Vec<u8>> {
    let uri = key.uri.as_ref().ok_or_else(|| {
        CdmError::License("Widevine EXT-X-KEY has no URI carrying init data".to_string())
    })?;

    if uri.scheme() != "data" {
        return Err(CdmError::License(format!(
            "Widevine key URI '{uri}' is not a data: URI carrying a PSSH box"
        )));
    }

    let opaque = uri.path();
    let payload = opaque.split_once(',').map(|(_, payload)| payload).ok_or_else(|| {
        CdmError::License(format!("data URI '{uri}' carries no payload"))
    })?;

    let decoded = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload.trim()))
        .map_err(|err| CdmError::License(format!("key URI payload is not base64: {err}")))?;

    if decoded.len() >= 8 && &decoded[4..8] == b"pssh" {
        return Ok(decoded);
    }

    // Apple Music's `METHOD=ISO-23001-7` HLS keys carry a bare 16-byte key ID
    // in `data:;base64,...`. Wrap it in a WidevineCencHeader protobuf
    // (`algorithm = AESCTR (1)`, `key_id = <16 bytes>`) before boxing in `pssh`.
    let pssh_data = if decoded.len() == 16 {
        let mut proto = Vec::with_capacity(20);
        proto.extend_from_slice(&[0x08, 0x01, 0x12, 0x10]);
        proto.extend_from_slice(&decoded);
        proto
    } else {
        decoded
    };

    // Wrap the Widevine protobuf payload in a version-0 PSSH box.
    let system_id: [u8; 16] = [
        0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21,
        0xed,
    ];
    let mut wrapped = Vec::with_capacity(32 + pssh_data.len());
    let total_size = (32 + pssh_data.len()) as u32;
    wrapped.extend_from_slice(&total_size.to_be_bytes());
    wrapped.extend_from_slice(b"pssh");
    wrapped.extend_from_slice(&[0, 0, 0, 0]); // version 0, flags 0
    wrapped.extend_from_slice(&system_id);
    wrapped.extend_from_slice(&(pssh_data.len() as u32).to_be_bytes()); // DataSize
    wrapped.extend_from_slice(&pssh_data);
    Ok(wrapped)
}

/// A segment cipher backed by a live Widevine session.
pub struct WidevineCdmCipher {
    session: WidevineSession,
    config: Mutex<Option<TencConfig>>,
}

impl std::fmt::Debug for WidevineCdmCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WidevineCdmCipher")
            .field("session_id", &self.session.session_id())
            .finish_non_exhaustive()
    }
}

impl WidevineCdmCipher {
    /// Build a cipher around a session that already has a usable key.
    pub fn new(session: WidevineSession) -> Self {
        Self {
            session,
            config: Mutex::new(None),
        }
    }
}

impl SegmentCipher for WidevineCdmCipher {
    fn name(&self) -> &str {
        "widevine-cdm"
    }

    fn decrypts_init(&self) -> bool {
        true
    }

    fn decrypt_init(&self, init: &[u8]) -> am_backend_native::Result<Vec<u8>> {
        let config = parse_init_config(init).map_err(|err| {
            am_backend_native::NativeError::Crypto(err.to_string())
        })?;
        // Seeking or replaying a cached cipher re-parses the init section, so
        // overwrite rather than failing on a second call.
        *self
            .config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(config);
        unprotect_init(init).map_err(|err| am_backend_native::NativeError::Crypto(err.to_string()))
    }

    fn decrypt(&self, _context: &SegmentContext, payload: &[u8]) -> am_backend_native::Result<Vec<u8>> {
        let config = self
            .config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or_else(|| {
                am_backend_native::NativeError::Crypto(
                    "Widevine segment arrived before its init section".to_string(),
                )
            })?;
        decrypt_segment(payload, &config, &self.session)
            .map_err(|err| am_backend_native::NativeError::Crypto(err.to_string()))
    }
}

/// [`DrmCipherProvider`] that routes Widevine keys through a CDM engine.
///
/// The engine is opened and initialized lazily on the first Widevine stream, so
/// a plain (unencrypted) library still works when no CDM is installed.
pub struct WidevineCdmFactory {
    engine: Mutex<Option<Arc<CdmEngine>>>,
    transport: Arc<dyn crate::session::LicenseTransport>,
    cdm_path: Option<std::path::PathBuf>,
    /// One session per distinct key: a second `build` for the same key reuses
    /// the licensed session instead of re-exchanging a license.
    ciphers: Mutex<HashMap<String, Arc<dyn SegmentCipher>>>,
}

impl std::fmt::Debug for WidevineCdmFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WidevineCdmFactory")
            .finish_non_exhaustive()
    }
}

impl WidevineCdmFactory {
    /// Create a factory over an already-initialized engine.
    pub fn with_engine(
        engine: Arc<CdmEngine>,
        transport: Arc<dyn crate::session::LicenseTransport>,
    ) -> Self {
        Self {
            engine: Mutex::new(Some(engine)),
            transport,
            cdm_path: None,
            ciphers: Mutex::new(HashMap::new()),
        }
    }

    /// Create a factory that opens (and later reuses) a CDM from `cdm_path`,
    /// or a discovered system CDM when `None`.
    pub fn new(
        cdm_path: Option<std::path::PathBuf>,
        transport: Arc<dyn crate::session::LicenseTransport>,
    ) -> Self {
        Self {
            engine: Mutex::new(None),
            transport,
            cdm_path,
            ciphers: Mutex::new(HashMap::new()),
        }
    }

    fn cache_key(key: &Key) -> String {
        format!(
            "{}|{}",
            key.keyformat.as_deref().unwrap_or(""),
            key.uri.as_ref().map(ToString::to_string).unwrap_or_default()
        )
    }

    fn engine(&self) -> Result<Arc<CdmEngine>> {
        let mut engine = self
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(engine) = engine.as_ref() {
            return Ok(engine.clone());
        }

        let opened = match &self.cdm_path {
            Some(path) => CdmEngine::open(path)?,
            None => CdmEngine::find()?,
        };
        opened.initialize()?;
        let shared = Arc::new(opened);
        *engine = Some(shared.clone());
        Ok(shared)
    }
}

#[async_trait::async_trait]
impl DrmCipherProvider for WidevineCdmFactory {
    fn handles(&self, key: &Key) -> bool {
        if let Some(kf) = key.keyformat.as_deref()
            && kf.eq_ignore_ascii_case(WIDEVINE_KEYFORMAT)
        {
            return true;
        }
        // Apple Music's `28:ctrp256` Widevine HLS manifests use
        // `METHOD=ISO-23001-7` with no `KEYFORMAT` and a `data:;base64,<KID>`
        // URI carrying the 16-byte key ID.
        matches!(
            &key.method,
            am_backend_native::hls::EncryptionMethod::Unsupported(m)
                if m.eq_ignore_ascii_case("ISO-23001-7")
        ) && key.keyformat.is_none()
            && key.uri.as_ref().is_some_and(|uri| uri.scheme() == "data")
    }

    async fn build(&self, key: &Key) -> am_backend_native::Result<Arc<dyn SegmentCipher>> {
        let cache_key = Self::cache_key(key);
        if let Some(cached) = self
            .ciphers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .cloned()
        {
            return Ok(cached);
        }

        let init_data = init_data_from_key(key)
            .map_err(|err| am_backend_native::NativeError::Crypto(err.to_string()))?;
        let engine = self
            .engine()
            .map_err(|err| am_backend_native::NativeError::Crypto(err.to_string()))?;

        let key_uri = key.uri.as_ref().map(url::Url::as_str);
        let session = WidevineSession::open_with_key_uri(
            engine,
            &init_data,
            key_uri,
            self.transport.as_ref(),
        )
        .await
        .map_err(|err| am_backend_native::NativeError::Crypto(err.to_string()))?;

        let cipher: Arc<dyn SegmentCipher> = Arc::new(WidevineCdmCipher::new(session));
        self.ciphers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(cache_key, cipher.clone());
        Ok(cipher)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_backend_native::hls::EncryptionMethod;

    fn widevine_key(uri: &str) -> Key {
        Key {
            method: EncryptionMethod::Unsupported("SAMPLE-AES".to_string()),
            uri: Some(Url::parse(uri).unwrap()),
            iv: None,
            keyformat: Some(WIDEVINE_KEYFORMAT.to_string()),
        }
    }

    #[test]
    fn extracts_pssh_from_data_uri() {
        // A minimal PSSH box (size 32, 'pssh', v0, Widevine system id, no KIDs).
        let pssh = {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&32u32.to_be_bytes());
            bytes.extend_from_slice(b"pssh");
            bytes.extend_from_slice(&[0, 0, 0, 0]);
            bytes.extend_from_slice(&[0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed]);
            bytes.extend_from_slice(&0u32.to_be_bytes());
            bytes
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(&pssh);
        let key = widevine_key(&format!("data:text/plain;base64,{encoded}"));

        assert_eq!(init_data_from_key(&key).unwrap(), pssh);
    }

    #[test]
    fn wraps_raw_system_data_in_pssh() {
        let key = widevine_key("data:text/plain;base64,AAECAwQ");
        let init = init_data_from_key(&key).unwrap();
        assert_eq!(&init[4..8], b"pssh");
        assert_eq!(init.len(), 32 + 5, "8 size/type + 4 ver/flags + 16 system id + 4 count + payload");
    }

    #[test]
    fn rejects_non_data_uris() {
        let err = init_data_from_key(&widevine_key("skd://key-id")).unwrap_err();
        assert!(err.to_string().contains("not a data: URI"), "{err}");
    }

    use url::Url;
}
