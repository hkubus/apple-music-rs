use am_api::{Album, AlbumAttributes, Playlist, PlaylistAttributes, Song, SongAttributes, TokenPair};
use am_core::{
    AppConfig, AppEvent, AppPaths, ArtworkCache, BackendKind, EventBus, FileTokenStore,
    LibraryCache, QueueItem, QueueManager, RepeatMode, TokenStore,
};
use am_playback::{PlaybackEvent, TrackRef};
use tempfile::TempDir;

fn sample_queue_item(id: &str, title: &str) -> QueueItem {
    QueueItem::new(
        TrackRef::catalog(id, "us"),
        title,
        "Test Artist",
        "Test Album",
        Some(180_000),
    )
}

fn sample_song(id: &str, name: &str, artist: &str, album: &str) -> Song {
    Song {
        id: id.into(),
        resource_type: "library-songs".into(),
        href: None,
        attributes: SongAttributes {
            name: name.into(),
            artist_name: artist.into(),
            album_name: album.into(),
            duration_in_millis: Some(210_000),
            track_number: Some(1),
            disc_number: Some(1),
            release_date: None,
            isrc: None,
            content_rating: None,
            genre_names: vec!["Electronic".into()],
            artwork: None,
            play_params: None,
            has_lyrics: Some(true),
        },
    }
}

#[test]
fn queue_repeat_modes_and_history() {
    let mut q = QueueManager::new();
    let items = vec![
        sample_queue_item("1", "Track A"),
        sample_queue_item("2", "Track B"),
        sample_queue_item("3", "Track C"),
    ];
    q.set_tracks(items, Some(0));
    assert_eq!(q.current().unwrap().title, "Track A");
    assert_eq!(q.up_next().len(), 2);

    // RepeatMode::Off
    assert_eq!(q.next().unwrap().title, "Track B");
    assert_eq!(q.next().unwrap().title, "Track C");
    assert!(q.next().is_none());
    assert_eq!(q.history().len(), 3);

    // RepeatMode::All wraps around
    q.set_repeat(RepeatMode::All);
    assert_eq!(q.next().unwrap().title, "Track A");
    assert_eq!(q.previous().unwrap().title, "Track C");
    assert_eq!(q.next().unwrap().title, "Track A");

    // RepeatMode::One repeats current track
    q.set_repeat(RepeatMode::One);
    assert_eq!(q.next().unwrap().title, "Track A");
    assert_eq!(q.next().unwrap().title, "Track A");
}

#[test]
fn queue_enqueue_next_and_shuffle_unshuffle_preserves_current_and_order() {
    let mut q = QueueManager::new();
    let items: Vec<QueueItem> = (1..=6)
        .map(|i| sample_queue_item(&i.to_string(), &format!("Track {i}")))
        .collect();
    q.set_tracks(items, Some(2)); // Current = Track 3

    // Enqueue Next inserts right after Track 3
    q.enqueue_next(sample_queue_item("99", "Up Next Special"));
    assert_eq!(q.up_next()[0].title, "Up Next Special");

    let original_titles: Vec<String> = q.items().iter().map(|i| i.title.clone()).collect();

    // Shuffle keeps current track ("Track 3") at index 0
    q.set_shuffle_with_seed(true, 42);
    assert!(q.is_shuffled());
    assert_eq!(q.current_index(), Some(0));
    assert_eq!(q.current().unwrap().title, "Track 3");

    // Unshuffle restores original order and keeps Track 3 selected
    q.set_shuffle_with_seed(false, 42);
    assert!(!q.is_shuffled());
    let restored_titles: Vec<String> = q.items().iter().map(|i| i.title.clone()).collect();
    assert_eq!(restored_titles, original_titles);
    assert_eq!(q.current().unwrap().title, "Track 3");
    assert_eq!(q.current_index(), Some(2));
}

#[test]
fn queue_remove_and_move_preserve_active_track() {
    let mut q = QueueManager::new();
    q.set_tracks(
        vec![
            sample_queue_item("1", "A"),
            sample_queue_item("2", "B"),
            sample_queue_item("3", "C"),
        ],
        Some(1),
    );
    assert_eq!(q.current().unwrap().title, "B");

    // Moving B from index 1 to index 2 updates current_index to 2
    assert!(q.move_item(1, 2));
    assert_eq!(q.current().unwrap().title, "B");
    assert_eq!(q.current_index(), Some(2));

    // Removing index 0 shifts current_index to 1
    let removed = q.remove(0).unwrap();
    assert_eq!(removed.title, "A");
    assert_eq!(q.current().unwrap().title, "B");
    assert_eq!(q.current_index(), Some(1));
}

#[test]
fn sqlite_library_cache_upsert_list_search_and_clear() {
    let mut cache = LibraryCache::open_in_memory().unwrap();

    let songs = vec![
        sample_song("i.1", "Get Lucky", "Daft Punk", "Random Access Memories"),
        sample_song("i.2", "Aerodynamic", "Daft Punk", "Discovery"),
        sample_song("i.3", "Midnight City", "M83", "Hurry Up, We're Dreaming"),
    ];
    cache.upsert_songs(&songs).unwrap();

    let albums = vec![Album {
        id: "l.1".into(),
        resource_type: "library-albums".into(),
        href: None,
        attributes: AlbumAttributes {
            name: "Discovery".into(),
            artist_name: "Daft Punk".into(),
            track_count: Some(14),
            release_date: None,
            genre_names: vec![],
            is_single: None,
            is_compilation: None,
            artwork: None,
            editorial_notes: None,
            play_params: None,
        },
    }];
    cache.upsert_albums(&albums).unwrap();

    let playlists = vec![Playlist {
        id: "p.1".into(),
        resource_type: "library-playlists".into(),
        href: None,
        attributes: PlaylistAttributes {
            name: "Late Night Drive".into(),
            curator_name: Some("Me".into()),
            description: None,
            can_edit: Some(true),
            has_catalog: Some(false),
            last_modified_date: None,
            artwork: None,
            play_params: None,
        },
    }];
    cache.upsert_playlists(&playlists).unwrap();

    let stats = cache.stats().unwrap();
    assert_eq!(stats.songs, 3);
    assert_eq!(stats.albums, 1);
    assert_eq!(stats.playlists, 1);

    // Alphabetical ordering
    let listed = cache.list_songs(10, 0).unwrap();
    assert_eq!(listed[0].attributes.name, "Aerodynamic");
    assert_eq!(listed[1].attributes.name, "Get Lucky");
    assert_eq!(listed[2].attributes.name, "Midnight City");

    // Case-insensitive search across artist & album
    let matches = cache.search_songs("daft", 10).unwrap();
    assert_eq!(matches.len(), 2);

    cache.set_meta("last_sync", "2026-12-11T15:00:00Z").unwrap();
    assert_eq!(
        cache.get_meta("last_sync").unwrap().as_deref(),
        Some("2026-12-11T15:00:00Z")
    );

    cache.clear().unwrap();
    assert_eq!(cache.stats().unwrap().songs, 0);
}

#[test]
fn config_and_restricted_file_token_store_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::from_root(tmp.path());

    // AppConfig defaults and persistence
    let mut cfg = AppConfig::load(&paths.config_file()).unwrap();
    assert_eq!(cfg.backend, BackendKind::Cdm);
    cfg.storefront = Some("pl".into());
    cfg.backend = BackendKind::Mock;
    cfg.save(&paths.config_file()).unwrap();

    let loaded_cfg = AppConfig::load(&paths.config_file()).unwrap();
    assert_eq!(loaded_cfg, cfg);

    // FileTokenStore saves with 0600 permissions on Unix
    let store = FileTokenStore::new(paths.tokens_file());
    assert!(store.load().unwrap().is_none());

    let pair = TokenPair::new("dev-jwt-secret", Some("user-token-secret"));
    store.save(&pair).unwrap();
    assert_eq!(store.load().unwrap(), Some(pair));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(paths.tokens_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    store.clear().unwrap();
    assert!(store.load().unwrap().is_none());
}

#[test]
fn artwork_cache_put_and_get() {
    let tmp = TempDir::new().unwrap();
    let cache = ArtworkCache::open(tmp.path().join("art")).unwrap();
    let url = "https://is1-ssl.mzstatic.com/image/thumb/300x300bb.jpg";

    assert!(cache.get_cached(url).is_none());
    let path = cache.put(url, b"fake-jpeg-bytes").unwrap();
    assert_eq!(cache.get_cached(url).unwrap(), path);
    assert_eq!(std::fs::read(&path).unwrap(), b"fake-jpeg-bytes");
}

#[tokio::test]
async fn event_bus_delivers_to_multiple_subscribers() {
    let bus = EventBus::new(16);
    let mut rx1 = bus.subscribe();
    let mut rx2 = bus.subscribe();

    assert_eq!(bus.publish(AppEvent::Playback(PlaybackEvent::Playing)), 2);
    assert_eq!(rx1.recv().await.unwrap(), AppEvent::Playback(PlaybackEvent::Playing));
    assert_eq!(rx2.recv().await.unwrap(), AppEvent::Playback(PlaybackEvent::Playing));
}

#[test]
fn queue_item_from_song_prefers_catalog_id_for_library_songs() {
    let mut catalog_backed = sample_song("i.3VBoBONTdAVg34Q", "Addiction", "Kanye West", "Late Registration");
    catalog_backed.attributes.play_params = Some(am_api::PlayParams {
        id: "i.3VBoBONTdAVg34Q".into(),
        kind: "song".into(),
        is_library: Some(true),
        catalog_id: Some("1440669350".into()),
    });
    let item = QueueItem::from_song(&catalog_backed, "pl");
    assert_eq!(item.track, TrackRef::catalog("1440669350", "pl"));

    let mut uploaded = sample_song("i.oOdPDBpclg5P06q", "Alien", "Kanye West", "Yandhi");
    uploaded.attributes.play_params = Some(am_api::PlayParams {
        id: "i.oOdPDBpclg5P06q".into(),
        kind: "song".into(),
        is_library: Some(true),
        catalog_id: None,
    });
    let uploaded_item = QueueItem::from_song(&uploaded, "pl");
    assert_eq!(uploaded_item.track, TrackRef::library("i.oOdPDBpclg5P06q", "pl"));
}
