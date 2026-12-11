//! HTTP license transport.
//!
//! The transport is dumb by design: the CDM builds the license request and
//! consumes the response, so this module only moves bytes and never looks at
//! their contents.

use crate::error::{CdmError, Result};
use crate::session::LicenseTransport;
use url::Url;

/// License endpoint used by Apple's web player.
///
/// This is the endpoint the MusicKit web player posts CDM license messages to;
/// if Apple changes it, override with [`HttpLicenseClient::new`] on a live
/// session capture.
pub const APPLE_MUSIC_LICENSE_URL: &str =
    "https://play.itunes.apple.com/WebObjects/MZPlay.woa/wa/acquireWebPlaybackLicense";

/// Posts CDM license messages to an HTTP endpoint.
///
/// The default configuration sends the raw CDM message as the request body and
/// expects the raw license response back. Servers that wrap licenses in JSON
/// can be handled with [`HttpLicenseClient::json_field`]; authentication
/// headers (`Music-User-Token`, `Authorization`, …) are added verbatim.
#[derive(Clone)]
pub struct HttpLicenseClient {
    client: reqwest::Client,
    endpoint: Url,
    headers: Vec<(String, String)>,
    json_field: Option<String>,
}

impl std::fmt::Debug for HttpLicenseClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpLicenseClient")
            .field("endpoint", &self.endpoint.as_str())
            .field("headers", &self.headers.iter().map(|(name, _)| name).collect::<Vec<_>>())
            .field("json_field", &self.json_field)
            .finish()
    }
}

impl HttpLicenseClient {
    /// Create a transport for `endpoint` posting and receiving raw bytes.
    pub fn new(endpoint: Url) -> Self {
        Self {
            client: reqwest::Client::new(),
            endpoint,
            headers: Vec::new(),
            json_field: None,
        }
    }

    /// Create a transport for Apple Music's web license endpoint.
    pub fn apple_music() -> Self {
        Self::new(
            Url::parse(APPLE_MUSIC_LICENSE_URL)
                .expect("the built-in license endpoint is a valid URL"),
        )
    }

    /// Add a request header sent with every license request.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Read the license from this base64 field of the JSON response instead of
    /// the raw response body.
    pub fn json_field(mut self, field: impl Into<String>) -> Self {
        self.json_field = Some(field.into());
        self
    }
}

#[async_trait::async_trait]
impl LicenseTransport for HttpLicenseClient {
    async fn license(&self, request: &[u8]) -> Result<Vec<u8>> {
        let mut req = self
            .client
            .post(self.endpoint.clone())
            .header("Content-Type", "application/octet-stream");
        for (name, value) in &self.headers {
            req = req.header(name, value);
        }

        let response = req
            .body(request.to_vec())
            .send()
            .await
            .map_err(|err| CdmError::License(format!("POST {}: {err}", self.endpoint)))?;

        let status = response.status();
        if !status.is_success() {
            return Err(CdmError::License(format!(
                "POST {} returned {status}",
                self.endpoint
            )));
        }

        let body = response
            .bytes()
            .await
            .map_err(|err| CdmError::License(format!("license response body: {err}")))?;

        match &self.json_field {
            None => Ok(body.to_vec()),
            Some(field) => {
                let json: serde_json::Value = serde_json::from_slice(&body).map_err(|err| {
                    CdmError::License(format!("license response is not JSON: {err}"))
                })?;
                let encoded = json.get(field).and_then(|value| value.as_str()).ok_or_else(|| {
                    CdmError::License(format!("license response lacks string field '{field}'"))
                })?;
                use base64::Engine;
                base64::engine::general_purpose::STANDARD
                    .decode(encoded.trim())
                    .map_err(|err| CdmError::License(format!("license field '{field}': {err}")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn posts_raw_and_returns_raw() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/license"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"raw-license".to_vec()))
            .mount(&server)
            .await;

        let client = HttpLicenseClient::new(Url::parse(&server.uri()).unwrap().join("/license").unwrap())
            .header("Music-User-Token", "tok");
        let response = client.license(b"request-bytes").await.unwrap();
        assert_eq!(response, b"raw-license");
    }

    #[tokio::test]
    async fn extracts_base64_json_field() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "license": "bGljZW5zZQ==" })),
            )
            .mount(&server)
            .await;

        let client =
            HttpLicenseClient::new(Url::parse(&server.uri()).unwrap()).json_field("license");
        let response = client.license(b"request").await.unwrap();
        assert_eq!(response, b"license");
    }

    #[tokio::test]
    async fn surfaces_http_errors() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;

        let client = HttpLicenseClient::new(Url::parse(&server.uri()).unwrap());
        let err = client.license(b"request").await.unwrap_err();
        assert!(err.to_string().contains("403"), "{err}");
    }
}
