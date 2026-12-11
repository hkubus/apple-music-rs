use am_api::{
    ApiError, AppleMusicClient, Artwork, AuthProvider, RetryPolicy, SearchType, TokenPair,
    parse_ttml, parse_ttml_timestamp,
};
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn storefront_sends_auth_headers_and_parses_response() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/me/storefront"))
        .and(header("authorization", "Bearer dev-jwt-123"))
        .and(header("music-user-token", "user-tok-456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{
                "id": "us",
                "type": "storefronts",
                "attributes": {
                    "name": "United States",
                    "defaultLanguageTag": "en-US",
                    "supportedLanguageTags": ["en-US", "es-MX"]
                }
            }]
        })))
        .mount(&server)
        .await;

    let client = AppleMusicClient::with_tokens(TokenPair::new("dev-jwt-123", Some("user-tok-456")))
        .unwrap()
        .with_base_url(server.uri())
        .unwrap();

    let sf = client.get_user_storefront().await.unwrap();
    assert_eq!(sf.id, "us");
    assert_eq!(sf.attributes.name, "United States");
    assert_eq!(sf.attributes.default_language_tag, "en-US");
}

#[tokio::test]
async fn catalog_search_parses_songs_albums_and_artwork_urls() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/catalog/us/search"))
        .and(query_param("term", "daft punk"))
        .and(query_param("types", "songs,albums"))
        .and(query_param("limit", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": {
                "songs": {
                    "data": [{
                        "id": "1440833098",
                        "type": "songs",
                        "attributes": {
                            "name": "Get Lucky",
                            "artistName": "Daft Punk",
                            "albumName": "Random Access Memories",
                            "durationInMillis": 369627,
                            "artwork": {
                                "width": 3000,
                                "height": 3000,
                                "url": "https://is1-ssl.mzstatic.com/image/thumb/{w}x{h}bb.jpg"
                            }
                        }
                    }]
                },
                "albums": {
                    "data": [{
                        "id": "617154241",
                        "type": "albums",
                        "attributes": {
                            "name": "Random Access Memories",
                            "artistName": "Daft Punk",
                            "trackCount": 13
                        }
                    }]
                }
            }
        })))
        .mount(&server)
        .await;

    let client = AppleMusicClient::with_tokens(TokenPair::new("dev-jwt", None::<String>))
        .unwrap()
        .with_base_url(server.uri())
        .unwrap();

    let results = client
        .search_catalog(
            "us",
            "daft punk",
            &[SearchType::Songs, SearchType::Albums],
            Some(5),
            None,
        )
        .await
        .unwrap();

    let songs = results.songs.unwrap().data;
    assert_eq!(songs.len(), 1);
    assert_eq!(songs[0].attributes.name, "Get Lucky");
    assert_eq!(
        songs[0].attributes.artwork.as_ref().unwrap().square_url(300),
        "https://is1-ssl.mzstatic.com/image/thumb/300x300bb.jpg"
    );

    let albums = results.albums.unwrap().data;
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0].attributes.track_count, Some(13));
}

#[tokio::test]
async fn rate_limit_429_retries_and_succeeds() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/me/library/songs"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/me/library/songs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{
                "id": "i.abc123",
                "type": "library-songs",
                "attributes": {
                    "name": "Instant Crush",
                    "artistName": "Daft Punk",
                    "albumName": "Random Access Memories"
                }
            }]
        })))
        .mount(&server)
        .await;

    let client = AppleMusicClient::with_tokens(TokenPair::new("dev-jwt", Some("user-tok")))
        .unwrap()
        .with_base_url(server.uri())
        .unwrap()
        .with_retry_policy(RetryPolicy {
            max_retries: 2,
            base_backoff: Duration::from_millis(10),
        });

    let songs = client.get_library_songs(Some(10), None).await.unwrap();
    assert_eq!(songs.data.len(), 1);
    assert!(songs.data[0].is_library());
}

struct RefreshingAuth {
    refresh_calls: AtomicUsize,
}

#[async_trait]
impl AuthProvider for RefreshingAuth {
    async fn tokens(&self) -> am_api::Result<TokenPair> {
        Ok(TokenPair::new("expired-token", Some("user-tok")))
    }

    async fn refresh(&self) -> am_api::Result<TokenPair> {
        self.refresh_calls.fetch_add(1, Ordering::SeqCst);
        Ok(TokenPair::new("fresh-token", Some("user-tok")))
    }
}

#[tokio::test]
async fn unauthorized_401_triggers_auth_refresh_once() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/me/storefront"))
        .and(header("authorization", "Bearer expired-token"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/me/storefront"))
        .and(header("authorization", "Bearer fresh-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{
                "id": "pl",
                "type": "storefronts",
                "attributes": {
                    "name": "Poland",
                    "defaultLanguageTag": "pl-PL"
                }
            }]
        })))
        .mount(&server)
        .await;

    let auth = Arc::new(RefreshingAuth {
        refresh_calls: AtomicUsize::new(0),
    });
    let client = AppleMusicClient::new(auth.clone())
        .unwrap()
        .with_base_url(server.uri())
        .unwrap();

    let sf = client.get_user_storefront().await.unwrap();
    assert_eq!(sf.id, "pl");
    assert_eq!(auth.refresh_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn api_error_envelope_is_surfaced() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/me/storefront"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "errors": [{
                "title": "Forbidden",
                "detail": "Missing Music-User-Token"
            }]
        })))
        .mount(&server)
        .await;

    let client = AppleMusicClient::with_tokens(TokenPair::new("dev-jwt", None::<String>))
        .unwrap()
        .with_base_url(server.uri())
        .unwrap();

    let err = client.get_user_storefront().await.unwrap_err();
    match err {
        ApiError::ApiResponse { status, message } => {
            assert_eq!(status, 403);
            assert!(message.contains("Forbidden"));
            assert!(message.contains("Missing Music-User-Token"));
        }
        other => panic!("expected ApiResponse error, got {other:?}"),
    }
}

#[test]
fn ttml_parser_extracts_timed_lines_and_syllables() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <tt xmlns="http://www.w3.org/ns/ttml">
      <body>
        <div>
          <p begin="00:12.500" end="00:16.000">Like the legend of the phoenix</p>
          <p begin="16.25s" end="20.00s"><span>All ends</span> <span>with beginnings</span></p>
          <p begin="01:02:03.100" end="01:02:05.000">Late line</p>
        </div>
      </body>
    </tt>"#;

    let lyrics = parse_ttml(xml).unwrap();
    assert_eq!(lyrics.lines.len(), 3);
    assert_eq!(lyrics.lines[0].start_ms, 12_500);
    assert_eq!(lyrics.lines[0].end_ms, 16_000);
    assert_eq!(lyrics.lines[0].text, "Like the legend of the phoenix");

    assert_eq!(lyrics.lines[1].start_ms, 16_250);
    assert_eq!(lyrics.lines[1].text, "All ends with beginnings");

    assert_eq!(lyrics.lines[2].start_ms, 3_723_100);
    assert_eq!(lyrics.line_at(13_000).unwrap().text, "Like the legend of the phoenix");
    assert!(lyrics.line_at(16_100).is_none());
}

#[test]
fn artwork_and_timestamp_helpers() {
    let art = Artwork {
        width: Some(1000),
        height: Some(1000),
        url: "https://example.com/{w}x{h}bb.jpg".into(),
        bg_color: None,
        text_color1: None,
        text_color2: None,
        text_color3: None,
        text_color4: None,
    };
    assert_eq!(art.url_for_size(640, 360), "https://example.com/640x360bb.jpg");
    assert_eq!(parse_ttml_timestamp("500ms").unwrap(), 500);
    assert_eq!(parse_ttml_timestamp("01:05.250").unwrap(), 65_250);
}
