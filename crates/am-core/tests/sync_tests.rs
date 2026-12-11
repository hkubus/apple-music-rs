//! Integration tests for [`am_core::sync`] pagination and cache persistence.

use am_api::{AppleMusicClient, TokenPair};
use am_core::LibraryCache;
use am_core::sync::{
    LAST_SYNC_META_KEY, sync_albums, sync_all, sync_artists, sync_playlists, sync_songs,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client_for(server: &MockServer) -> AppleMusicClient {
    AppleMusicClient::with_tokens(TokenPair::new("dev-jwt-123", Some("user-tok-456")))
        .expect("client")
        .with_base_url(server.uri())
        .expect("base url")
}

fn song(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "type": "library-songs",
        "attributes": {
            "name": name,
            "artistName": "Artist",
            "albumName": "Album",
            "durationInMillis": 180_000
        }
    })
}

fn album(id: &str) -> Value {
    json!({
        "id": id,
        "type": "library-albums",
        "attributes": { "name": format!("album {id}"), "artistName": "Artist", "trackCount": 10 }
    })
}

fn artist(id: &str) -> Value {
    json!({
        "id": id,
        "type": "library-artists",
        "attributes": { "name": format!("artist {id}") }
    })
}

fn playlist(id: &str) -> Value {
    json!({
        "id": id,
        "type": "library-playlists",
        "attributes": { "name": format!("playlist {id}"), "curatorName": "Curator" }
    })
}

fn page(items: Vec<Value>, next: Option<&str>) -> ResponseTemplate {
    let mut body = json!({ "data": items });
    if let Some(next) = next {
        body["next"] = json!(next);
    }
    ResponseTemplate::new(200).set_body_json(body)
}

async fn mount_page(
    server: &MockServer,
    endpoint: &str,
    offset: u32,
    limit: u32,
    items: Vec<Value>,
    next: Option<&str>,
) {
    Mock::given(method("GET"))
        .and(path(endpoint))
        .and(query_param("offset", offset.to_string()))
        .and(query_param("limit", limit.to_string()))
        .respond_with(page(items, next))
        .mount(server)
        .await;
}

#[tokio::test]
async fn sync_songs_walks_every_page() {
    let server = MockServer::start().await;
    let endpoint = "/v1/me/library/songs";

    mount_page(
        &server,
        endpoint,
        0,
        100,
        vec![song("1", "Alpha"), song("2", "Bravo")],
        Some("/v1/me/library/songs?offset=2"),
    )
    .await;
    mount_page(
        &server,
        endpoint,
        2,
        100,
        vec![song("3", "Charlie"), song("4", "Delta")],
        Some("/v1/me/library/songs?offset=4"),
    )
    .await;
    mount_page(&server, endpoint, 4, 100, vec![song("5", "Echo")], None).await;

    let client = client_for(&server);
    let mut cache = LibraryCache::open_in_memory().expect("cache");

    let written = sync_songs(&client, &mut cache, None)
        .await
        .expect("sync songs");

    assert_eq!(written, 5);
    assert_eq!(cache.stats().expect("stats").songs, 5);

    let cached = cache.list_songs(10, 0).expect("list songs");
    let names: Vec<&str> = cached.iter().map(|s| s.attributes.name.as_str()).collect();
    assert_eq!(names, vec!["Alpha", "Bravo", "Charlie", "Delta", "Echo"]);

    let requests = server
        .received_requests()
        .await
        .expect("recorded requests")
        .into_iter()
        .filter(|request| request.url.path() == endpoint)
        .count();
    assert_eq!(requests, 3, "expected one request per page");
}

#[tokio::test]
async fn sync_songs_stops_at_max_items() {
    let server = MockServer::start().await;
    let endpoint = "/v1/me/library/songs";

    mount_page(
        &server,
        endpoint,
        0,
        2,
        vec![song("1", "Alpha"), song("2", "Bravo")],
        Some("/v1/me/library/songs?offset=2"),
    )
    .await;

    let client = client_for(&server);
    let mut cache = LibraryCache::open_in_memory().expect("cache");

    let written = sync_songs(&client, &mut cache, Some(2))
        .await
        .expect("sync songs");

    assert_eq!(written, 2);
    assert_eq!(cache.stats().expect("stats").songs, 2);

    let requests = server
        .received_requests()
        .await
        .expect("recorded requests")
        .into_iter()
        .filter(|request| request.url.path() == endpoint)
        .count();
    assert_eq!(requests, 1, "max_items must stop the pagination walk");
}

#[tokio::test]
async fn sync_all_populates_every_section_and_records_last_sync() {
    let server = MockServer::start().await;
    let client = client_for(&server);
    let mut cache = LibraryCache::open_in_memory().expect("cache");

    mount_page(
        &server,
        "/v1/me/library/songs",
        0,
        100,
        vec![song("1", "Alpha")],
        Some("/v1/me/library/songs?offset=1"),
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/songs",
        1,
        100,
        vec![song("2", "Bravo"), song("3", "Charlie")],
        None,
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/albums",
        0,
        100,
        vec![album("10")],
        None,
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/artists",
        0,
        100,
        vec![artist("20"), artist("21")],
        None,
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/playlists",
        0,
        100,
        vec![
            playlist("30"),
            playlist("31"),
            playlist("32"),
            playlist("33"),
        ],
        None,
    )
    .await;

    assert!(cache.get_meta(LAST_SYNC_META_KEY).expect("meta").is_none());

    let summary = sync_all(&client, &mut cache, None).await.expect("sync all");

    assert_eq!(summary.songs, 3);
    assert_eq!(summary.albums, 1);
    assert_eq!(summary.artists, 2);
    assert_eq!(summary.playlists, 4);
    assert_eq!(summary.total(), 10);

    let stats = cache.stats().expect("stats");
    assert_eq!(stats.songs, 3);
    assert_eq!(stats.albums, 1);
    assert_eq!(stats.artists, 2);
    assert_eq!(stats.playlists, 4);

    let last_sync = cache
        .get_meta(LAST_SYNC_META_KEY)
        .expect("meta")
        .expect("last_sync recorded");
    let timestamp: u64 = last_sync.parse().expect("unix timestamp");
    assert!(timestamp > 1_600_000_000);
}

#[tokio::test]
async fn sync_persists_to_sqlite_across_cache_reopen() {
    let server = MockServer::start().await;
    let client = client_for(&server);
    let dir = tempfile::tempdir().expect("temp dir");
    let db_path = dir.path().join("library.sqlite3");

    mount_page(
        &server,
        "/v1/me/library/songs",
        0,
        100,
        vec![song("1", "Alpha"), song("2", "Bravo")],
        Some("/v1/me/library/songs?offset=2"),
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/songs",
        2,
        100,
        vec![song("3", "Charlie")],
        None,
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/albums",
        0,
        100,
        vec![album("10")],
        None,
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/artists",
        0,
        100,
        vec![artist("20")],
        None,
    )
    .await;
    mount_page(
        &server,
        "/v1/me/library/playlists",
        0,
        100,
        vec![playlist("30")],
        None,
    )
    .await;

    {
        let mut cache = LibraryCache::open(&db_path).expect("cache");
        let summary = sync_all(&client, &mut cache, None).await.expect("sync all");
        assert_eq!(summary.total(), 6);
    }

    let reopened = LibraryCache::open(&db_path).expect("reopen cache");
    let stats = reopened.stats().expect("stats");
    assert_eq!(stats.songs, 3);
    assert_eq!(stats.albums, 1);
    assert_eq!(stats.artists, 1);
    assert_eq!(stats.playlists, 1);

    let songs = reopened.list_songs(10, 0).expect("list songs");
    assert_eq!(songs.len(), 3);
    assert!(
        reopened
            .get_meta(LAST_SYNC_META_KEY)
            .expect("meta")
            .is_some(),
        "last_sync survives a reopen"
    );
    assert_eq!(
        reopened.search_songs("charlie", 10).expect("search").len(),
        1
    );

    // Individual section helpers round-trip against the same file and upsert
    // idempotently instead of duplicating rows.
    let mut cache = reopened;
    assert_eq!(
        sync_albums(&client, &mut cache, None)
            .await
            .expect("sync albums"),
        1
    );
    assert_eq!(
        sync_artists(&client, &mut cache, None)
            .await
            .expect("sync artists"),
        1
    );
    assert_eq!(
        sync_playlists(&client, &mut cache, None)
            .await
            .expect("sync playlists"),
        1
    );

    let stats = cache.stats().expect("stats");
    assert_eq!(stats.albums, 1);
    assert_eq!(stats.artists, 1);
    assert_eq!(stats.playlists, 1);
}
