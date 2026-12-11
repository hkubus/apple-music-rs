//! Apple Music web-playback stream resolution and Widevine license exchange.
//!
//! Together, [`AppleWebPlaybackResolver`] and [`AppleLicenseClient`] bridge
//! Apple Music's web endpoints into `am-backend-native` and `am-backend-cdm`:
//!
//! 1. [`AppleWebPlaybackResolver`] posts a track ID to Apple's `webPlayback`
//!    endpoint, picks the Widevine-compatible HLS rendition (`28:ctrp256`
//!    256 kbps AAC, falling back to `32:ctrp64` or any `.m3u8` asset), and
//!    records the track's `adamId` in a shared [`ApplePlaybackContext`].
//! 2. When `Fetcher` encounters the playlist's Widevine `EXT-X-KEY`,
//!    [`AppleLicenseClient`] wraps the CDM's challenge alongside that `adamId`
//!    and key URI into the JSON envelope expected by
//!    `acquireWebPlaybackLicense` and returns the decoded license bytes.

use crate::cdm::KEY_SYSTEM_WIDEVINE;
use crate::error::{CdmError, Result};
use crate::license::APPLE_MUSIC_LICENSE_URL;
use crate::session::LicenseTransport;
use am_backend_native::error::NativeError;
use am_backend_native::source::{MediaSource, StreamResolver};
use am_playback::TrackRef;
use base64::Engine;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tracing::debug;
use url::Url;

/// Apple Music web-player stream resolution endpoint.
pub const APPLE_MUSIC_WEB_PLAYBACK_URL: &str =
    "https://play.itunes.apple.com/WebObjects/MZPlay.woa/wa/webPlayback";

const APPLE_ORIGIN: &str = "https://music.apple.com";
const APPLE_REFERER: &str = "https://music.apple.com/";
const APPLE_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
struct ActiveTrack {
    adam_id: String,
    is_library: bool,
}

/// Shared track metadata passed from [`AppleWebPlaybackResolver`] to
/// [`AppleLicenseClient`].
#[derive(Debug, Default)]
pub struct ApplePlaybackContext {
    active: Mutex<Option<ActiveTrack>>,
}

impl ApplePlaybackContext {
    pub fn new() -> Self {
        Self::default()
    }

    fn set(&self, adam_id: String, is_library: bool) {
        *self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(ActiveTrack {
            adam_id,
            is_library,
        });
    }

    fn get(&self) -> Option<ActiveTrack> {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Build a matched `(resolver, license_client)` pair sharing a playback context.
pub fn apple_playback_pair(
    developer_token: impl Into<String>,
    music_user_token: impl Into<String>,
) -> (AppleWebPlaybackResolver, AppleLicenseClient) {
    let dev = developer_token.into();
    let mut_tok = music_user_token.into();
    let context = Arc::new(ApplePlaybackContext::new());
    let resolver = AppleWebPlaybackResolver::new(dev.clone(), mut_tok.clone(), context.clone());
    let license = AppleLicenseClient::new(dev, mut_tok, context);
    (resolver, license)
}

/// Resolves Apple Music [`TrackRef`]s into Widevine HLS [`MediaSource`] URLs
/// via Apple's `webPlayback` endpoint.
#[derive(Clone)]
pub struct AppleWebPlaybackResolver {
    client: reqwest::Client,
    endpoint: Url,
    developer_token: String,
    music_user_token: String,
    context: Arc<ApplePlaybackContext>,
}

impl std::fmt::Debug for AppleWebPlaybackResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppleWebPlaybackResolver")
            .field("endpoint", &self.endpoint.as_str())
            .finish_non_exhaustive()
    }
}

impl AppleWebPlaybackResolver {
    pub fn new(
        developer_token: impl Into<String>,
        music_user_token: impl Into<String>,
        context: Arc<ApplePlaybackContext>,
    ) -> Self {
        Self {
            client: reqwest::Client::new(),
            endpoint: Url::parse(APPLE_MUSIC_WEB_PLAYBACK_URL)
                .expect("built-in webPlayback URL is valid"),
            developer_token: developer_token.into(),
            music_user_token: music_user_token.into(),
            context,
        }
    }

    /// Override the `webPlayback` endpoint URL (primarily for tests).
    pub fn with_endpoint(mut self, endpoint: Url) -> Self {
        self.endpoint = endpoint;
        self
    }
}

#[async_trait::async_trait]
impl StreamResolver for AppleWebPlaybackResolver {
    async fn resolve(&self, track: &TrackRef) -> am_backend_native::Result<MediaSource> {
        let body = if track.is_library && !track.track_id.chars().all(|c| c.is_ascii_digit()) {
            json!({ "universalLibraryId": track.track_id })
        } else {
            json!({ "salableAdamId": track.track_id })
        };

        let response = self
            .client
            .post(self.endpoint.clone())
            .header("Authorization", format!("Bearer {}", self.developer_token))
            .header("media-user-token", &self.music_user_token)
            .header("Music-User-Token", &self.music_user_token)
            .header("User-Agent", APPLE_USER_AGENT)
            .header("Origin", APPLE_ORIGIN)
            .header("Referer", APPLE_REFERER)
            .json(&body)
            .send()
            .await
            .map_err(|err| NativeError::Transport(format!("webPlayback request failed: {err}")))?;

        let status = response.status();
        let payload: Value = response.json().await.map_err(|err| {
            NativeError::Transport(format!("webPlayback returned non-JSON ({status}): {err}"))
        })?;

        if !status.is_success() {
            return Err(NativeError::Transport(format!(
                "webPlayback returned HTTP {status}: {}",
                summarize_apple_error(&payload)
            )));
        }

        if let Some(err_msg) = apple_failure_message(&payload) {
            return Err(NativeError::Transport(format!(
                "webPlayback rejected track {}: {err_msg}",
                track.track_id
            )));
        }

        let song = payload
            .get("songList")
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .ok_or_else(|| {
                NativeError::Unresolved(format!(
                    "{} (webPlayback returned empty songList)",
                    track.track_id
                ))
            })?;

        let adam_id = song
            .get("songId")
            .and_then(|v| {
                v.as_str()
                    .map(ToOwned::to_owned)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            })
            .unwrap_or_else(|| track.track_id.clone());

        let assets = song
            .get("assets")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                NativeError::Unresolved(format!(
                    "{} (webPlayback song entry has no assets)",
                    track.track_id
                ))
            })?;

        let (flavor, raw_url) = pick_widevine_hls_asset(assets).ok_or_else(|| {
            NativeError::Unresolved(format!(
                "{} (no Widevine/HLS asset found in webPlayback response)",
                track.track_id
            ))
        })?;

        let url = Url::parse(raw_url).map_err(|err| NativeError::Url {
            value: raw_url.to_string(),
            reason: err.to_string(),
        })?;

        debug!(
            track_id = %track.track_id,
            %adam_id,
            %flavor,
            "resolved Apple Music webPlayback asset"
        );
        self.context.set(adam_id, track.is_library);

        Ok(MediaSource::from_parsed(url))
    }
}

/// Choose the highest-priority Widevine HLS asset from Apple's `assets` array.
///
/// Preference order:
/// 1. `28:ctrp256` (256 kbps AAC Widevine — web player standard)
/// 2. `32:ctrp64` (64 kbps HE-AAC Widevine)
/// 3. Any `flavor` containing `ctrp` with an `.m3u8` URL
/// 4. Any asset whose `URL` points to an `.m3u8` playlist
fn pick_widevine_hls_asset(assets: &[Value]) -> Option<(&str, &str)> {
    let candidates: Vec<(&str, &str)> = assets
        .iter()
        .filter_map(|asset| {
            let url = asset.get("URL").and_then(Value::as_str)?;
            let flavor = asset
                .get("flavor")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            Some((flavor, url))
        })
        .collect();

    for preferred in ["28:ctrp256", "32:ctrp64"] {
        if let Some(found) = candidates.iter().find(|(flavor, _)| *flavor == preferred) {
            return Some(*found);
        }
    }

    if let Some(found) = candidates
        .iter()
        .find(|(flavor, url)| flavor.contains("ctrp") && url.contains(".m3u8"))
    {
        return Some(*found);
    }

    if let Some(found) = candidates.iter().find(|(_, url)| url.contains(".m3u8")) {
        return Some(*found);
    }

    // Uploaded iCloud Music Library tracks are served as direct container URLs
    // (e.g. `.m4a` / `.mp3`) rather than Widevine HLS playlists.
    candidates
        .into_iter()
        .find(|(_, url)| url.starts_with("http://") || url.starts_with("https://"))
}

/// [`LicenseTransport`] speaking Apple Music's `acquireWebPlaybackLicense`
/// JSON protocol.
#[derive(Clone)]
pub struct AppleLicenseClient {
    client: reqwest::Client,
    endpoint: Url,
    developer_token: String,
    music_user_token: String,
    context: Arc<ApplePlaybackContext>,
}

impl std::fmt::Debug for AppleLicenseClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppleLicenseClient")
            .field("endpoint", &self.endpoint.as_str())
            .finish_non_exhaustive()
    }
}

impl AppleLicenseClient {
    pub fn new(
        developer_token: impl Into<String>,
        music_user_token: impl Into<String>,
        context: Arc<ApplePlaybackContext>,
    ) -> Self {
        Self {
            client: reqwest::Client::new(),
            endpoint: Url::parse(APPLE_MUSIC_LICENSE_URL)
                .expect("built-in Apple license URL is valid"),
            developer_token: developer_token.into(),
            music_user_token: music_user_token.into(),
            context,
        }
    }

    /// Override the license endpoint URL (primarily for tests).
    pub fn with_endpoint(mut self, endpoint: Url) -> Self {
        self.endpoint = endpoint;
        self
    }

    async fn exchange(&self, request: &[u8], key_uri: Option<&str>) -> Result<Vec<u8>> {
        let active = self.context.get().ok_or_else(|| {
            CdmError::License(
                "AppleLicenseClient has no active track context; resolve a track first".into(),
            )
        })?;
        let uri = key_uri.ok_or_else(|| {
            CdmError::License("Apple license request requires the EXT-X-KEY URI".into())
        })?;

        let challenge_b64 = base64::engine::general_purpose::STANDARD.encode(request);
        let body = json!({
            "adamId": active.adam_id,
            "challenge": challenge_b64,
            "isLibrary": active.is_library,
            "key-system": KEY_SYSTEM_WIDEVINE,
            "uri": uri,
            "user-initiated": true,
        });

        let response = self
            .client
            .post(self.endpoint.clone())
            .header("Authorization", format!("Bearer {}", self.developer_token))
            .header("media-user-token", &self.music_user_token)
            .header("Music-User-Token", &self.music_user_token)
            .header("User-Agent", APPLE_USER_AGENT)
            .header("Origin", APPLE_ORIGIN)
            .header("Referer", APPLE_REFERER)
            .json(&body)
            .send()
            .await
            .map_err(|err| CdmError::License(format!("POST {}: {err}", self.endpoint)))?;

        let status = response.status();
        let payload: Value = response.json().await.map_err(|err| {
            CdmError::License(format!(
                "license endpoint returned non-JSON ({status}): {err}"
            ))
        })?;

        if !status.is_success() {
            return Err(CdmError::License(format!(
                "POST {} returned HTTP {status}: {}",
                self.endpoint,
                summarize_apple_error(&payload)
            )));
        }

        if let Some(code) = payload.get("status").and_then(Value::as_i64)
            && code != 0
        {
            return Err(CdmError::License(format!(
                "Apple license server returned status {code}: {}",
                summarize_apple_error(&payload)
            )));
        }

        let encoded = payload
            .get("license")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                CdmError::License(format!(
                    "Apple license response lacks 'license' field ({})",
                    summarize_apple_error(&payload)
                ))
            })?;

        base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|err| CdmError::License(format!("invalid base64 in 'license' field: {err}")))
    }
}

#[async_trait::async_trait]
impl LicenseTransport for AppleLicenseClient {
    async fn license(&self, request: &[u8]) -> Result<Vec<u8>> {
        self.exchange(request, None).await
    }

    async fn license_with_key_uri(
        &self,
        request: &[u8],
        key_uri: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.exchange(request, key_uri).await
    }
}

fn apple_failure_message(payload: &Value) -> Option<String> {
    if payload.get("failureType").is_some() {
        return Some(summarize_apple_error(payload));
    }
    None
}

fn summarize_apple_error(payload: &Value) -> String {
    let ft = payload.get("failureType").and_then(Value::as_str);
    let msg = payload
        .get("customerMessage")
        .and_then(Value::as_str)
        .or_else(|| payload.get("errorMessage").and_then(Value::as_str));
    match (ft, msg) {
        (Some(ft), Some(msg)) => format!("{msg} (failureType={ft})"),
        (None, Some(msg)) => msg.to_string(),
        (Some(ft), None) => format!("failureType={ft}"),
        (None, None) => payload.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn resolves_ctrp256_and_exchanges_json_license() {
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/webPlayback"))
            .and(header("Authorization", "Bearer dev-jwt"))
            .and(header("Music-User-Token", "user-tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "songList": [{
                    "songId": "1440833098",
                    "assets": [
                        {
                            "flavor": "32:ctrp64",
                            "URL": "https://cdn.example/low.m3u8"
                        },
                        {
                            "flavor": "28:ctrp256",
                            "URL": "https://cdn.example/high.m3u8"
                        }
                    ]
                }]
            })))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/acquireWebPlaybackLicense"))
            .and(header("Authorization", "Bearer dev-jwt"))
            .and(header("Music-User-Token", "user-tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": 0,
                "license": "bGljZW5zZS1ieXRlcw=="
            })))
            .mount(&server)
            .await;

        let base = Url::parse(&server.uri()).unwrap();
        let (resolver, license) = apple_playback_pair("dev-jwt", "user-tok");
        let resolver = resolver.with_endpoint(base.join("/webPlayback").unwrap());
        let license = license.with_endpoint(base.join("/acquireWebPlaybackLicense").unwrap());

        let source = resolver
            .resolve(&TrackRef::catalog("1440833098", "us"))
            .await
            .unwrap();
        assert_eq!(
            source,
            MediaSource::Hls(Url::parse("https://cdn.example/high.m3u8").unwrap())
        );

        let raw_license = license
            .license_with_key_uri(b"challenge-bytes", Some("data:text/plain;base64,AAAA"))
            .await
            .unwrap();
        assert_eq!(raw_license, b"license-bytes");
    }

    #[tokio::test]
    async fn surfaces_apple_license_error_status() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/acquireWebPlaybackLicense"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": -1001,
                "errorMessage": "invalid user token"
            })))
            .mount(&server)
            .await;

        let ctx = Arc::new(ApplePlaybackContext::new());
        ctx.set("123".into(), false);
        let base = Url::parse(&server.uri()).unwrap();
        let license = AppleLicenseClient::new("dev", "bad", ctx)
            .with_endpoint(base.join("/acquireWebPlaybackLicense").unwrap());

        let err = license
            .license_with_key_uri(b"req", Some("data:text/plain;base64,AA=="))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid user token"), "{err}");
    }
}
