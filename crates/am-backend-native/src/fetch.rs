//! Network and local-file access for playlists, keys, and segments.
//!
//! `file://` URLs are supported alongside HTTP(S) so the pipeline can be driven
//! from disk in tests and for local playback without a special code path.

use crate::cipher::{Aes128CbcCipher, DrmCipherProvider, IdentityCipher, SegmentCipher, UnsupportedCipher};
use crate::error::{NativeError, Result};
use crate::hls::{ByteRange, EncryptionMethod, Key, MediaPlaylist, Playlist};
use bytes::Bytes;
use reqwest::header::RANGE;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::debug;
use url::Url;

/// Default per-request timeout.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Maximum in-memory raw segment bytes retained before decryption.
const MAX_RAW_CACHE_BYTES: usize = 10 * 1024 * 1024;
/// Maximum in-memory decrypted segment bytes retained for instant seeking & track skipping.
const MAX_DECRYPTED_CACHE_BYTES: usize = 12 * 1024 * 1024;

struct ByteCache {
    entries: HashMap<(String, Option<ByteRange>), Bytes>,
    total_bytes: usize,
    max_bytes: usize,
}

impl ByteCache {
    fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            max_bytes,
        }
    }

    fn get(&self, key: &(String, Option<ByteRange>)) -> Option<Bytes> {
        self.entries.get(key).cloned()
    }

    fn insert(&mut self, key: (String, Option<ByteRange>), value: Bytes) {
        if value.len() > self.max_bytes {
            return;
        }
        if self.total_bytes + value.len() > self.max_bytes {
            self.entries.clear();
            self.total_bytes = 0;
        }
        if let Some(prev) = self.entries.insert(key, value.clone()) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
        }
        self.total_bytes += value.len();
    }

    fn remove(&mut self, key: &(String, Option<ByteRange>)) {
        if let Some(prev) = self.entries.remove(key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

/// Fetches playlist text, decryption keys, and media segments, with in-memory
/// caching for near-instant seeking within the active track.
pub struct Fetcher {
    client: reqwest::Client,
    keys: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    /// Builds ciphers for DRM keys (see [`DrmCipherProvider`]).
    drm_provider: Option<Arc<dyn DrmCipherProvider>>,
    /// Ciphers built by `drm_provider`, cached per key.
    drm_ciphers: Mutex<HashMap<String, Arc<dyn SegmentCipher>>>,
    /// Serializes in-flight DRM license exchanges so `play` reuses a license
    /// already being exchanged by `prefetch` instead of duplicating it.
    drm_build_lock: tokio::sync::Mutex<()>,
    /// Parsed media playlists cached by master/playlist URL.
    playlists: Mutex<HashMap<String, (Url, MediaPlaylist)>>,
    /// Init sections and segments cached for the active track.
    segments: Mutex<ByteCache>,
    /// Decrypted plaintext segments and unprotected init sections cached for
    /// zero-CDM-overhead repeated seeks.
    decrypted: Mutex<ByteCache>,
    /// Playlist URLs that already have an in-flight or completed whole-track prefetch.
    prefetched_urls: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for Fetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fetcher").finish_non_exhaustive()
    }
}

impl Default for Fetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetcher {
    /// Create a fetcher with the default HTTP client.
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            client,
            keys: Mutex::new(HashMap::new()),
            drm_provider: None,
            drm_ciphers: Mutex::new(HashMap::new()),
            drm_build_lock: tokio::sync::Mutex::new(()),
            playlists: Mutex::new(HashMap::new()),
            segments: Mutex::new(ByteCache::new(MAX_RAW_CACHE_BYTES)),
            decrypted: Mutex::new(ByteCache::new(MAX_DECRYPTED_CACHE_BYTES)),
            prefetched_urls: Mutex::new(HashSet::new()),
        }
    }

    /// Create a fetcher around an existing client.
    pub fn with_client(client: reqwest::Client) -> Self {
        Self {
            client,
            keys: Mutex::new(HashMap::new()),
            drm_provider: None,
            drm_ciphers: Mutex::new(HashMap::new()),
            drm_build_lock: tokio::sync::Mutex::new(()),
            playlists: Mutex::new(HashMap::new()),
            segments: Mutex::new(ByteCache::new(MAX_RAW_CACHE_BYTES)),
            decrypted: Mutex::new(ByteCache::new(MAX_DECRYPTED_CACHE_BYTES)),
            prefetched_urls: Mutex::new(HashSet::new()),
        }
    }

    /// Look up already-decrypted segment or unprotected init bytes in RAM.
    pub fn decrypted_bytes(&self, url: &Url, range: Option<ByteRange>) -> Option<Bytes> {
        let key = (url.as_str().to_string(), range);
        self.decrypted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
    }

    /// Store decrypted plaintext segment or unprotected init bytes in RAM,
    /// evicting its raw encrypted twin so we never hold both copies at once.
    pub fn insert_decrypted_bytes(&self, url: &Url, range: Option<ByteRange>, data: Bytes) {
        let key = (url.as_str().to_string(), range);
        self.segments
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key);
        self.decrypted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, data);
    }

    /// Claim ownership of whole-track prefetch for `url`. Returns `true` once
    /// per URL so repeated seeks do not spawn duplicate downloads.
    pub fn claim_prefetch(&self, url: &Url) -> bool {
        self.prefetched_urls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(url.as_str().to_string())
    }

    /// Release a prefetch claim (e.g. if the download was cancelled or failed).
    pub fn release_prefetch(&self, url: &Url) {
        self.prefetched_urls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(url.as_str());
    }

    /// Clear cached playlists and segments (called when switching to a new track).
    pub fn clear_media_cache(&self) {
        self.playlists
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.segments
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.decrypted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.prefetched_urls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// Register a DRM cipher provider (a CDM bridge).
    ///
    /// When a segment carries only DRM keys, the fetcher asks the provider to
    /// build a cipher; segments keep playing instead of failing with
    /// [`NativeError::ProtectedStream`].
    pub fn with_drm_provider(mut self, provider: Arc<dyn DrmCipherProvider>) -> Self {
        self.drm_provider = Some(provider);
        self
    }

    /// Check whether `(url, range)` is already present in either in-memory byte cache.
    pub fn is_cached(&self, url: &Url, range: Option<ByteRange>) -> bool {
        let key = (url.as_str().to_string(), range);
        self.decrypted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
            .is_some()
            || self
                .segments
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&key)
                .is_some()
    }

    /// Insert pre-fetched bytes directly into the in-memory byte cache.
    pub fn insert_cached_bytes(&self, url: &Url, range: Option<ByteRange>, data: Bytes) {
        let key = (url.as_str().to_string(), range);
        self.segments
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, data);
    }

    /// Fetch a resource bypassing the byte cache, streaming chunks and calling
    /// `on_progress(bytes_received, total_expected_bytes)` as data arrives.
    pub async fn fetch_raw_range_with_progress(
        &self,
        url: &Url,
        range: Option<ByteRange>,
        mut on_progress: impl FnMut(u64, u64),
    ) -> Result<Bytes> {
        let mut request = self.client.get(url.as_str());
        if let Some(range) = range {
            request = request.header(
                RANGE,
                format!("bytes={}-{}", range.offset, range.end_inclusive()),
            );
        }
        let mut response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(NativeError::Transport(format!(
                "GET {url} returned {status}"
            )));
        }
        let expected = range
            .map(|r| r.length)
            .or_else(|| response.content_length())
            .unwrap_or(0);
        let mut buf = Vec::with_capacity(expected.min(32 * 1024 * 1024) as usize);
        let mut last_reported: u64 = 0;
        while let Some(chunk) = response.chunk().await? {
            buf.extend_from_slice(&chunk);
            let received = buf.len() as u64;
            if received.saturating_sub(last_reported) >= 96 * 1024 || received >= expected {
                last_reported = received;
                on_progress(received, expected);
            }
        }
        Ok(Bytes::from(buf))
    }

    /// Fetch a resource bypassing the byte cache (used for coalesced range prefetches).
    pub async fn fetch_raw_range(&self, url: &Url, range: Option<ByteRange>) -> Result<Bytes> {
        self.fetch_raw_range_with_progress(url, range, |_, _| {}).await
    }

    /// Fetch a resource, optionally a byte sub-range of it.
    pub async fn bytes(&self, url: &Url, range: Option<ByteRange>) -> Result<Bytes> {
        match url.scheme() {
            "file" => {
                let path = url.to_file_path().map_err(|_| NativeError::Url {
                    value: url.to_string(),
                    reason: "not a valid file URL".to_string(),
                })?;
                let data = tokio::fs::read(path).await?;
                Ok(match range {
                    Some(range) => slice_range(&data, range, url)?,
                    None => Bytes::from(data),
                })
            }
            "http" | "https" => {
                let cache_key = (url.as_str().to_string(), range);
                if let Some(cached) = self
                    .segments
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(&cache_key)
                {
                    return Ok(cached);
                }

                let mut request = self.client.get(url.as_str());
                if let Some(range) = range {
                    request = request.header(
                        RANGE,
                        format!("bytes={}-{}", range.offset, range.end_inclusive()),
                    );
                }

                let response = request.send().await?;
                let status = response.status();
                if !status.is_success() {
                    return Err(NativeError::Transport(format!(
                        "GET {url} returned {status}"
                    )));
                }

                let body = response.bytes().await?;
                if let Some(range) = range
                    && body.len() as u64 != range.length
                {
                    debug!(
                        url = %url,
                        requested = range.length,
                        received = body.len(),
                        "byte range response length differs from the request"
                    );
                }
                self.segments
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(cache_key, body.clone());
                Ok(body)
            }
            scheme => Err(NativeError::Url {
                value: url.to_string(),
                reason: format!("unsupported URL scheme '{scheme}'"),
            }),
        }
    }

    /// Fetch `url` as UTF-8 text.
    pub async fn text(&self, url: &Url) -> Result<String> {
        let bytes = self.bytes(url, None).await?;
        String::from_utf8(bytes.to_vec()).map_err(|err| {
            NativeError::Manifest(format!("playlist at {url} is not valid UTF-8: {err}"))
        })
    }

    /// Load a media playlist, following one level of master playlist variant selection.
    ///
    /// Returns the playlist together with the URL it was loaded from, which is the
    /// base for any relative segment references.
    pub async fn load_media_playlist(&self, url: &Url) -> Result<(Url, MediaPlaylist)> {
        if let Some(cached) = self
            .playlists
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(url.as_str())
            .cloned()
        {
            return Ok(cached);
        }

        let text = self.text(url).await?;
        let loaded = match Playlist::parse(&text, url)? {
            Playlist::Media(media) => (url.clone(), media),
            Playlist::Master(master) => {
                let variant = master.best_variant().ok_or_else(|| {
                    NativeError::Manifest("master playlist has no usable variant".to_string())
                })?;
                debug!(
                    variant = %variant.uri,
                    bandwidth = ?variant.bandwidth,
                    "selected HLS variant"
                );
                let variant_url = variant.uri.clone();
                let text = self.text(&variant_url).await?;
                match Playlist::parse(&text, &variant_url)? {
                    Playlist::Media(media) => (variant_url, media),
                    Playlist::Master(_) => {
                        return Err(NativeError::Manifest(
                            "master playlist points at another master playlist".to_string(),
                        ));
                    }
                }
            }
        };

        self.playlists
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(url.as_str().to_string(), loaded.clone());
        Ok(loaded)
    }

    /// Build the cipher for a segment from its `EXT-X-KEY` set.
    ///
    /// A segment may carry several keys, one per `KEYFORMAT`. The playable one
    /// is preferred; when every key belongs to a DRM system, the registered
    /// [`DrmCipherProvider`] is asked to build a cipher (and its result cached
    /// per key, so a CDM license is exchanged once per key); otherwise this
    /// returns [`NativeError::ProtectedStream`] instead of guessing at
    /// ciphertext.
    pub async fn cipher_for(&self, keys: &[Key]) -> Result<Arc<dyn SegmentCipher>> {
        if let Some(key) = keys.iter().find(|key| key.is_playable()) {
            return Ok(match &key.method {
                EncryptionMethod::None => Arc::new(IdentityCipher),
                EncryptionMethod::Aes128 => {
                    let uri = key.uri.as_ref().ok_or_else(|| {
                        NativeError::Manifest("AES-128 key without a URI".to_string())
                    })?;
                    let material = self.key_material(uri).await?;
                    Arc::new(Aes128CbcCipher::new(&material)?)
                }
                EncryptionMethod::Unsupported(method) => Arc::new(UnsupportedCipher {
                    method: method.clone(),
                }),
            });
        }

        if keys.is_empty() {
            return Ok(Arc::new(IdentityCipher));
        }

        let provider = self.drm_provider.as_ref().ok_or_else(|| {
            NativeError::ProtectedStream {
                systems: drm_systems(keys),
            }
        })?;
        let key = keys
            .iter()
            .find(|key| provider.handles(key))
            .ok_or_else(|| NativeError::ProtectedStream {
                systems: drm_systems(keys),
            })?;

        let cache_key = format!(
            "{}|{}",
            key.keyformat.as_deref().unwrap_or(""),
            key.uri.as_ref().map(ToString::to_string).unwrap_or_default()
        );
        if let Some(cached) = self
            .drm_ciphers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .cloned()
        {
            return Ok(cached);
        }

        // Coalesce concurrent license exchanges for the same key (e.g. when
        // `play` catches up to an in-flight `prefetch`).
        let _guard = self.drm_build_lock.lock().await;
        if let Some(cached) = self
            .drm_ciphers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .cloned()
        {
            return Ok(cached);
        }

        let cipher = provider.build(key).await?;
        self.drm_ciphers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(cache_key, cipher.clone());
        Ok(cipher)
    }

    /// Verify that every segment from `start_index` can be decrypted: either it
    /// is playable without a CDM, or the registered [`DrmCipherProvider`]
    /// handles one of its keys.
    ///
    /// This is the pipeline's cheap pre-flight check, run before any segment is
    /// downloaded.
    pub fn assert_playable_from(&self, playlist: &MediaPlaylist, start_index: usize) -> Result<()> {
        for segment in &playlist.segments[start_index..] {
            if segment.is_playable() {
                continue;
            }
            let handled = self
                .drm_provider
                .as_ref()
                .is_some_and(|provider| segment.keys.iter().any(|key| provider.handles(key)));
            if handled {
                continue;
            }
            return Err(NativeError::ProtectedStream {
                systems: drm_systems(&segment.keys),
            });
        }
        Ok(())
    }

    async fn key_material(&self, uri: &Url) -> Result<Vec<u8>> {
        let cache_key = uri.to_string();
        if let Some(cached) = self
            .keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .cloned()
        {
            return Ok(cached.as_ref().clone());
        }

        let material = self.bytes(uri, None).await?.to_vec();
        self.keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(cache_key, Arc::new(material.clone()));
        Ok(material)
    }
}

/// Sorted, deduplicated DRM system names for a key set.
fn drm_systems(keys: &[Key]) -> String {
    keys.iter()
        .map(Key::drm_system)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(", ")
}

fn slice_range(data: &[u8], range: ByteRange, url: &Url) -> Result<Bytes> {
    let start = usize::try_from(range.offset).unwrap_or(usize::MAX);
    let end = start.saturating_add(usize::try_from(range.length).unwrap_or(usize::MAX));
    if start >= data.len() {
        return Err(NativeError::Transport(format!(
            "byte range {}..{end} is outside {url} ({} bytes)",
            range.offset,
            data.len()
        )));
    }
    let end = end.min(data.len());
    Ok(Bytes::copy_from_slice(&data[start..end]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hls::{ByteRange, InitSection};

    fn fixture_url(name: &str) -> Url {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hls")
            .join(name);
        Url::from_file_path(path).unwrap()
    }

    #[tokio::test]
    async fn reads_file_urls_and_byte_ranges() {
        let fetcher = Fetcher::new();
        let url = fixture_url("media.mp4");

        let whole = fetcher.bytes(&url, None).await.unwrap();
        assert!(whole.len() > 1000);

        let ranged = fetcher
            .bytes(
                &url,
                Some(ByteRange {
                    offset: 0,
                    length: 765,
                }),
            )
            .await
            .unwrap();
        assert_eq!(ranged.len(), 765);
        assert_eq!(&ranged[..], &whole[..765]);

        let past_end = fetcher
            .bytes(
                &url,
                Some(ByteRange {
                    offset: 10_000_000,
                    length: 10,
                }),
            )
            .await;
        assert!(past_end.is_err());
    }

    #[tokio::test]
    async fn loads_a_real_fmp4_playlist() {
        let fetcher = Fetcher::new();
        let manifest = fixture_url("index.m3u8");

        let (_url, media) = fetcher.load_media_playlist(&manifest).await.unwrap();

        assert_eq!(media.segments.len(), 5);
        assert!(media.end_list);
        // ffmpeg writes Apple-style single-file playlists with byte ranges.
        let first = &media.segments[0];
        assert!(first.init.is_some());
        assert!(first.byte_range.is_some());
        assert_eq!(first.uri, fixture_url("media.mp4"));
    }

    #[tokio::test]
    async fn builds_identity_and_unsupported_ciphers() {
        let fetcher = Fetcher::new();
        assert_eq!(
            fetcher.cipher_for(&[]).await.unwrap().name(),
            "none",
            "segments without a key are played as-is"
        );

        let unsupported = Key {
            method: EncryptionMethod::Unsupported("SAMPLE-AES".to_string()),
            uri: Some(Url::parse("https://k.test/key").unwrap()),
            iv: None,
            keyformat: Some("com.apple.streamingkeydelivery".to_string()),
        };
        let err = fetcher.cipher_for(&[unsupported]).await.unwrap_err();
        assert!(
            matches!(&err, NativeError::ProtectedStream { systems } if systems.contains("FairPlay")),
            "a DRM-only key set must not decrypt: {err}"
        );
    }

    #[tokio::test]
    async fn drm_key_is_skipped_when_a_plain_key_is_present() {
        let fetcher = Fetcher::new();
        let drm = Key {
            method: EncryptionMethod::Unsupported("SAMPLE-AES".to_string()),
            uri: Some(Url::parse("skd://key-id").unwrap()),
            iv: None,
            keyformat: Some("com.apple.streamingkeydelivery".to_string()),
        };
        let plain = Key {
            method: EncryptionMethod::None,
            uri: None,
            iv: None,
            keyformat: Some("identity".to_string()),
        };

        let cipher = fetcher.cipher_for(&[drm, plain]).await.unwrap();
        assert_eq!(cipher.name(), "none");
    }

    #[tokio::test]
    async fn missing_key_uri_is_an_error() {
        let fetcher = Fetcher::new();
        let key = Key {
            method: EncryptionMethod::Aes128,
            uri: None,
            iv: None,
            keyformat: None,
        };
        assert!(fetcher.cipher_for(&[key]).await.is_err());
    }

    #[test]
    fn init_sections_and_ranges_are_copyable() {
        // Keeps the public structs constructible from outside the crate.
        let init = InitSection {
            uri: Url::parse("file:///tmp/init.mp4").unwrap(),
            byte_range: Some(ByteRange {
                offset: 0,
                length: 16,
            }),
        };
        assert_eq!(init.byte_range.unwrap().length, 16);
    }
}
