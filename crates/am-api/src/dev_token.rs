//! Automatic extraction of Apple Music's public web-player developer JWT.
//!
//! `https://music.apple.com` embeds a shared MusicKit ES256 developer token in
//! its frontend JavaScript bundle. Fetching it directly lets personal-use
//! clients authenticate without requiring a paid Apple Developer Program key.

use crate::error::{ApiError, Result};
use base64::Engine;
use url::Url;

/// Base URL of the Apple Music web player.
pub const APPLE_MUSIC_WEB_URL: &str = "https://music.apple.com/";

/// Base64url prefix of `{"` — every JSON-header JWT begins with `eyJ`.
const JWT_PREFIX: &str = "eyJ";

/// Fetch Apple Music's public web-player developer JWT from `https://music.apple.com/`.
pub async fn fetch_web_developer_token() -> Result<String> {
    let client = reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        )
        .build()?;
    let base = Url::parse(APPLE_MUSIC_WEB_URL)
        .map_err(|err| ApiError::Auth(format!("invalid Apple Music web URL: {err}")))?;
    fetch_web_developer_token_from(&client, &base).await
}

/// Fetch the developer JWT from a custom `base_url` (used by tests).
pub async fn fetch_web_developer_token_from(
    client: &reqwest::Client,
    base_url: &Url,
) -> Result<String> {
    let html_resp = client.get(base_url.clone()).send().await?;
    let status = html_resp.status();
    if !status.is_success() {
        return Err(ApiError::Auth(format!(
            "GET {base_url} returned HTTP {status} while looking for web developer token"
        )));
    }
    let html = html_resp.text().await?;

    // Some pages embed the token directly in HTML/meta tags; check first.
    if let Some(token) = extract_es256_jwt(&html) {
        return Ok(token);
    }

    let script_paths = extract_bundle_script_srcs(&html);
    if script_paths.is_empty() {
        return Err(ApiError::Auth(
            "could not locate any JavaScript bundle references on music.apple.com".into(),
        ));
    }

    for src in script_paths {
        let script_url = match base_url.join(&src) {
            Ok(url) => url,
            Err(_) => continue,
        };
        let resp = match client.get(script_url).send().await {
            Ok(resp) if resp.status().is_success() => resp,
            _ => continue,
        };
        if let Ok(body) = resp.text().await
            && let Some(token) = extract_es256_jwt(&body)
        {
            return Ok(token);
        }
    }

    Err(ApiError::Auth(
        "could not find a MusicKit ES256 developer JWT in music.apple.com bundles".into(),
    ))
}

/// Extract candidate JS bundle `src` paths from HTML, prioritizing `index*.js`.
pub(crate) fn extract_bundle_script_srcs(html: &str) -> Vec<String> {
    let mut index_bundles = Vec::new();
    let mut other_bundles = Vec::new();

    let mut rest = html;
    while let Some(pos) = rest.find("<script") {
        rest = &rest[pos + 7..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..tag_end];
        rest = &rest[tag_end + 1..];

        if let Some(src) = extract_attr(tag, "src")
            && src.ends_with(".js")
        {
            if src.contains("index") {
                index_bundles.push(src.to_string());
            } else {
                other_bundles.push(src.to_string());
            }
        }
    }

    index_bundles.extend(other_bundles);
    index_bundles
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let double = format!("{name}=\"");
    if let Some(start) = tag.find(&double) {
        let after = &tag[start + double.len()..];
        if let Some(end) = after.find('"') {
            return Some(&after[..end]);
        }
    }
    let single = format!("{name}='");
    if let Some(start) = tag.find(&single) {
        let after = &tag[start + single.len()..];
        if let Some(end) = after.find('\'') {
            return Some(&after[..end]);
        }
    }
    None
}

/// Find the first valid 3-segment ES256 JWT (`header.payload.signature`) in `text`.
pub(crate) fn extract_es256_jwt(text: &str) -> Option<String> {
    let mut search = text;
    while let Some(pos) = search.find(JWT_PREFIX) {
        let candidate_slice = &search[pos..];
        let end = candidate_slice
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'))
            .unwrap_or(candidate_slice.len());
        let candidate = &candidate_slice[..end];
        let mut parts = candidate.split('.');
        if let (Some(h), Some(p), Some(s), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && h.len() >= 20
            && p.len() >= 20
            && s.len() >= 40
            && p.starts_with(JWT_PREFIX)
            && is_es256_jwt_header(h)
        {
            return Some(candidate.to_string());
        }
        search = &candidate_slice[JWT_PREFIX.len()..];
    }
    None
}

fn is_es256_jwt_header(header_b64: &str) -> bool {
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(header_b64)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(header_b64))
    else {
        return false;
    };
    let Ok(header) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    header.get("alg").and_then(serde_json::Value::as_str) == Some("ES256")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const FAKE_JWT: &str = "eyJhbGciOiJFUzI1NiIsInR5cCI6IkpXVCIsImtpZCI6IldlYlBsYXlLaWQifQ.\
        eyJpc3MiOiJBTVBXZWJQbGF5IiwiaWF0IjoxNzAwMDAwMDAwLCJleHAiOjE4MDAwMDAwMDB9.\
        ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_ABCDEF";

    #[test]
    fn extracts_index_bundle_first() {
        let html = r#"
            <html><head>
            <script src="/assets/vendor-123.js"></script>
            <script type="module" crossorigin src="/assets/index~abc123.js"></script>
            </head></html>
        "#;
        let srcs = extract_bundle_script_srcs(html);
        assert_eq!(srcs, vec!["/assets/index~abc123.js", "/assets/vendor-123.js"]);
    }

    #[test]
    fn extracts_es256_jwt_from_js_source() {
        let js = format!(r#"const cfg={{token:"{FAKE_JWT}",env:"prod"}};"#);
        assert_eq!(extract_es256_jwt(&js).as_deref(), Some(FAKE_JWT));
    }

    #[tokio::test]
    async fn fetches_developer_token_from_bundle() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"<!doctype html><script type="module" src="/assets/index-abc.js"></script>"#,
            ))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/assets/index-abc.js"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(format!(r#"window.__TOKEN__="{FAKE_JWT}";"#)),
            )
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let base = Url::parse(&server.uri()).unwrap();
        let token = fetch_web_developer_token_from(&client, &base)
            .await
            .unwrap();
        assert_eq!(token, FAKE_JWT);
    }
}
