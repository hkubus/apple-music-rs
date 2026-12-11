//! Snapshot of library metadata used by the GUI, plus the offline demo dataset.
//!
//! The snapshot is filled from `am_core::LibraryCache` when a cache exists, and from
//! bundled demo content otherwise, so the window is always interactive.

use crate::state::LibraryTab;
use crate::theme::{M3Theme, Rgb8};
use am_api::{
    Album, AlbumAttributes, Artist, ArtistAttributes, Artwork, LyricLine, Playlist,
    PlaylistAttributes, Song, SongAttributes, SyncedLyrics,
};

/// What kind of media a grid card represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Album,
    Playlist,
    Artist,
}

impl CardKind {
    pub fn label(self) -> &'static str {
        match self {
            CardKind::Album => "Album",
            CardKind::Playlist => "Playlist",
            CardKind::Artist => "Artist",
        }
    }
}

/// A uniform card model for album/playlist/artist grids.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaCard {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: CardKind,
    /// Whether this resource belongs to the user's personal library (`l.*`, `p.*`, `r.*`).
    pub is_library: bool,
    /// Palette seed resolved from the artwork metadata.
    pub seed: Rgb8,
    /// Apple artwork CDN URL, rendered as a real image once downloaded.
    pub artwork: Option<String>,
}

impl MediaCard {
    fn from_album(album: &Album) -> Self {
        Self {
            id: album.id.clone(),
            title: album.attributes.name.clone(),
            subtitle: album.attributes.artist_name.clone(),
            kind: CardKind::Album,
            is_library: album.resource_type.starts_with("library-") || album.id.starts_with("l."),
            seed: seed_of(&album.attributes.artwork),
            artwork: artwork_url_of(&album.attributes.artwork),
        }
    }

    fn from_playlist(playlist: &Playlist) -> Self {
        Self {
            id: playlist.id.clone(),
            title: playlist.attributes.name.clone(),
            subtitle: playlist
                .attributes
                .curator_name
                .clone()
                .unwrap_or_else(|| "Your library".into()),
            kind: CardKind::Playlist,
            is_library: playlist.resource_type.starts_with("library-")
                || playlist.id.starts_with("p."),
            seed: seed_of(&playlist.attributes.artwork),
            artwork: artwork_url_of(&playlist.attributes.artwork),
        }
    }

    fn from_artist(artist: &Artist) -> Self {
        Self {
            id: artist.id.clone(),
            title: artist.attributes.name.clone(),
            subtitle: artist
                .attributes
                .genre_names
                .first()
                .cloned()
                .unwrap_or_default(),
            kind: CardKind::Artist,
            is_library: artist.resource_type.starts_with("library-") || artist.id.starts_with("r."),
            seed: seed_of(&artist.attributes.artwork),
            artwork: artwork_url_of(&artist.attributes.artwork),
        }
    }

    fn from_song_row(song: &Song) -> Self {
        Self {
            id: song.id.clone(),
            title: song.attributes.name.clone(),
            subtitle: song.attributes.artist_name.clone(),
            kind: CardKind::Album,
            is_library: song.is_library(),
            seed: seed_of(&song.attributes.artwork),
            artwork: artwork_url_of(&song.attributes.artwork),
        }
    }
}

/// Apple artwork CDN URL for a resource, when it has one.
fn artwork_url_of(artwork: &Option<Artwork>) -> Option<String> {
    artwork.as_ref().map(|artwork| artwork.url.clone())
}

fn seed_of(artwork: &Option<Artwork>) -> Rgb8 {
    artwork
        .as_ref()
        .map(M3Theme::seed_from_artwork)
        .unwrap_or(crate::theme::DEFAULT_SEED)
}

/// One row in a track list.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackRow {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub seed: Rgb8,
    /// Apple artwork CDN URL, rendered as a real thumbnail once downloaded.
    pub artwork: Option<String>,
}

impl TrackRow {
    pub fn from_song(song: &Song) -> Self {
        Self {
            id: song.id.clone(),
            title: song.attributes.name.clone(),
            artist: song.attributes.artist_name.clone(),
            album: song.attributes.album_name.clone(),
            duration_ms: song.attributes.duration_in_millis,
            seed: seed_of(&song.attributes.artwork),
            artwork: artwork_url_of(&song.attributes.artwork),
        }
    }

    /// Build a row from a queued (already-resolved) track.
    pub fn from_queue_item(item: &am_core::QueueItem) -> Self {
        Self {
            id: item.track.track_id.clone(),
            title: item.title.clone(),
            artist: item.artist.clone(),
            album: item.album.clone(),
            duration_ms: item.duration_ms,
            seed: crate::theme::DEFAULT_SEED,
            artwork: item.artwork_url.clone(),
        }
    }

    pub fn duration_label(&self) -> String {
        self.duration_ms
            .map(crate::state::format_duration)
            .unwrap_or_else(|| "--:--".into())
    }
}

/// Everything the Library screen can browse.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibrarySnapshot {
    pub songs: Vec<Song>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
}

impl LibrarySnapshot {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
            && self.albums.is_empty()
            && self.artists.is_empty()
            && self.playlists.is_empty()
    }

    pub fn total(&self) -> usize {
        self.songs.len() + self.albums.len() + self.artists.len() + self.playlists.len()
    }

    /// Rows for the Songs tab, capped at `limit`.
    pub fn track_rows(&self, limit: usize) -> Vec<TrackRow> {
        self.songs
            .iter()
            .take(limit)
            .map(TrackRow::from_song)
            .collect()
    }

    /// Cards for the given library segment.
    pub fn cards(&self, tab: LibraryTab, limit: usize) -> Vec<MediaCard> {
        match tab {
            LibraryTab::Songs => self
                .songs
                .iter()
                .take(limit)
                .map(MediaCard::from_song_row)
                .collect(),
            LibraryTab::Albums => self
                .albums
                .iter()
                .take(limit)
                .map(MediaCard::from_album)
                .collect(),
            LibraryTab::Artists => self
                .artists
                .iter()
                .take(limit)
                .map(MediaCard::from_artist)
                .collect(),
            LibraryTab::Playlists => self
                .playlists
                .iter()
                .take(limit)
                .map(MediaCard::from_playlist)
                .collect(),
        }
    }

    /// Hero picks for the Home screen: albums first, then playlists.
    pub fn rotation(&self, limit: usize) -> Vec<MediaCard> {
        let mut cards: Vec<MediaCard> = self.albums.iter().map(MediaCard::from_album).collect();
        cards.extend(self.playlists.iter().map(MediaCard::from_playlist));
        cards.truncate(limit);
        cards
    }

    /// Seed color of the first album with artwork metadata.
    pub fn hero_seed(&self) -> Rgb8 {
        self.rotation(1)
            .first()
            .map(|card| card.seed)
            .unwrap_or(crate::theme::DEFAULT_SEED)
    }

    /// Offline substring search across the cached snapshot.
    pub fn search(&self, query: &str, limit: usize) -> SearchSnapshot {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return SearchSnapshot::default();
        }
        let matches = |haystack: &str| haystack.to_lowercase().contains(&needle);

        SearchSnapshot {
            songs: self
                .songs
                .iter()
                .filter(|song| {
                    matches(&song.attributes.name)
                        || matches(&song.attributes.artist_name)
                        || matches(&song.attributes.album_name)
                })
                .take(limit)
                .cloned()
                .collect(),
            albums: self
                .albums
                .iter()
                .filter(|album| {
                    matches(&album.attributes.name) || matches(&album.attributes.artist_name)
                })
                .take(limit)
                .cloned()
                .collect(),
            artists: self
                .artists
                .iter()
                .filter(|artist| matches(&artist.attributes.name))
                .take(limit)
                .cloned()
                .collect(),
            playlists: self
                .playlists
                .iter()
                .filter(|playlist| {
                    matches(&playlist.attributes.name)
                        || playlist
                            .attributes
                            .curator_name
                            .as_deref()
                            .is_some_and(matches)
                })
                .take(limit)
                .cloned()
                .collect(),
            query: query.trim().to_string(),
        }
    }
}

/// Grouped search results shown on the Search screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchSnapshot {
    pub query: String,
    pub songs: Vec<Song>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
}

impl SearchSnapshot {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
            && self.albums.is_empty()
            && self.artists.is_empty()
            && self.playlists.is_empty()
    }

    pub fn total(&self) -> usize {
        self.songs.len() + self.albums.len() + self.artists.len() + self.playlists.len()
    }

    pub fn track_rows(&self, limit: usize) -> Vec<TrackRow> {
        self.songs
            .iter()
            .take(limit)
            .map(TrackRow::from_song)
            .collect()
    }

    pub fn cards(&self, limit: usize) -> Vec<MediaCard> {
        let mut cards: Vec<MediaCard> = self.albums.iter().map(MediaCard::from_album).collect();
        cards.extend(self.playlists.iter().map(MediaCard::from_playlist));
        cards.extend(self.artists.iter().map(MediaCard::from_artist));
        cards.truncate(limit);
        cards
    }
}

fn artwork(url_id: &str, bg: &str) -> Artwork {
    Artwork {
        width: Some(600),
        height: Some(600),
        url: format!("https://is1-ssl.mzstatic.com/image/thumb/{url_id}/600x600bb.jpg"),
        bg_color: Some(bg.to_string()),
        text_color1: Some("#ffffff".into()),
        text_color2: None,
        text_color3: None,
        text_color4: None,
    }
}

fn song(id: &str, title: &str, artist: &str, album: &str, ms: u64, bg: &str) -> Song {
    Song {
        id: id.into(),
        resource_type: "library-songs".into(),
        href: None,
        attributes: SongAttributes {
            name: title.into(),
            artist_name: artist.into(),
            album_name: album.into(),
            duration_in_millis: Some(ms),
            track_number: Some(1),
            disc_number: Some(1),
            release_date: None,
            isrc: None,
            content_rating: None,
            genre_names: vec![],
            artwork: Some(artwork(id, bg)),
            play_params: None,
            has_lyrics: Some(true),
        },
    }
}

fn album(id: &str, title: &str, artist: &str, tracks: u32, bg: &str) -> Album {
    Album {
        id: id.into(),
        resource_type: "library-albums".into(),
        href: None,
        attributes: AlbumAttributes {
            name: title.into(),
            artist_name: artist.into(),
            track_count: Some(tracks),
            release_date: Some("2024-05-17".into()),
            genre_names: vec!["Electronic".into()],
            is_single: None,
            is_compilation: None,
            artwork: Some(artwork(id, bg)),
            editorial_notes: None,
            play_params: None,
        },
    }
}

fn artist(id: &str, name: &str, genre: &str, bg: &str) -> Artist {
    Artist {
        id: id.into(),
        resource_type: "library-artists".into(),
        href: None,
        attributes: ArtistAttributes {
            name: name.into(),
            genre_names: vec![genre.into()],
            artwork: Some(artwork(id, bg)),
        },
    }
}

fn playlist(id: &str, name: &str, curator: &str, bg: &str) -> Playlist {
    Playlist {
        id: id.into(),
        resource_type: "library-playlists".into(),
        href: None,
        attributes: PlaylistAttributes {
            name: name.into(),
            curator_name: Some(curator.into()),
            description: None,
            can_edit: Some(true),
            has_catalog: Some(true),
            last_modified_date: None,
            artwork: Some(artwork(id, bg)),
            play_params: None,
        },
    }
}

/// Bundled content so the UI is fully explorable without tokens or network access.
pub fn demo_snapshot() -> LibrarySnapshot {
    LibrarySnapshot {
        songs: vec![
            song(
                "1",
                "Midnight City Lights",
                "Nova Hart",
                "Neon Bloom",
                231_000,
                "#5B2C8D",
            ),
            song(
                "2",
                "Paper Planes",
                "Nova Hart",
                "Neon Bloom",
                204_000,
                "#5B2C8D",
            ),
            song(
                "3",
                "Crimson Tide",
                "The Velvet Hours",
                "Slow Static",
                198_000,
                "#A81E43",
            ),
            song(
                "4",
                "Glasshouse",
                "The Velvet Hours",
                "Slow Static",
                256_000,
                "#A81E43",
            ),
            song(
                "5",
                "Northern Lines",
                "Kite Season",
                "Cold Signal",
                221_000,
                "#1B6E7A",
            ),
            song(
                "6",
                "Afterglow",
                "Kite Season",
                "Cold Signal",
                189_000,
                "#1B6E7A",
            ),
            song(
                "7",
                "Sunset Protocol",
                "Mira Bloom",
                "Rosewater",
                244_000,
                "#C2410C",
            ),
            song(
                "8",
                "Low Orbit",
                "Mira Bloom",
                "Rosewater",
                233_000,
                "#C2410C",
            ),
            song(
                "9",
                "Static Bloom",
                "Ari Kestrel",
                "Grain",
                207_000,
                "#3F5B2C",
            ),
            song(
                "10",
                "Paperweight",
                "Ari Kestrel",
                "Grain",
                212_000,
                "#3F5B2C",
            ),
        ],
        albums: vec![
            album("a1", "Neon Bloom", "Nova Hart", 10, "#5B2C8D"),
            album("a2", "Slow Static", "The Velvet Hours", 9, "#A81E43"),
            album("a3", "Cold Signal", "Kite Season", 12, "#1B6E7A"),
            album("a4", "Rosewater", "Mira Bloom", 8, "#C2410C"),
            album("a5", "Grain", "Ari Kestrel", 11, "#3F5B2C"),
            album("a6", "Long Exposure", "Sable Court", 14, "#22406E"),
        ],
        artists: vec![
            artist("ar1", "Nova Hart", "Synthpop", "#5B2C8D"),
            artist("ar2", "The Velvet Hours", "Dream Pop", "#A81E43"),
            artist("ar3", "Kite Season", "Ambient", "#1B6E7A"),
            artist("ar4", "Mira Bloom", "R&B", "#C2410C"),
            artist("ar5", "Ari Kestrel", "Indie Folk", "#3F5B2C"),
            artist("ar6", "Sable Court", "Shoegaze", "#22406E"),
        ],
        playlists: vec![
            playlist("p1", "Heavy Rotation", "Made for you", "#FA2D48"),
            playlist("p2", "Late Night Drive", "Nova Hart", "#3B0764"),
            playlist("p3", "Focus Flow", "Apple Music", "#0F766E"),
            playlist("p4", "Sunday Morning", "Mira Bloom", "#B45309"),
        ],
    }
}

/// Demo timed lyrics so the lyrics panel animates without a network fetch.
pub fn demo_lyrics(title: &str) -> SyncedLyrics {
    let lines = [
        format!("{title} — demo lyrics"),
        "the city hums in a lower key".to_string(),
        "and every light is a slower wave".to_string(),
        "hold the note until it turns to glass".to_string(),
        "we are the echo, we are the room".to_string(),
        "count the minutes down to static".to_string(),
        "and let the pattern break apart".to_string(),
        "expressive, effortless, out of time".to_string(),
    ];
    SyncedLyrics {
        lines: lines
            .into_iter()
            .enumerate()
            .map(|(index, text)| LyricLine {
                start_ms: index as u64 * 8_000,
                end_ms: index as u64 * 8_000 + 8_000,
                text,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_snapshot_is_populated() {
        let snapshot = demo_snapshot();
        assert!(!snapshot.is_empty());
        assert_eq!(snapshot.songs.len(), 10);
        assert_eq!(snapshot.albums.len(), 6);
        assert_eq!(snapshot.artists.len(), 6);
        assert_eq!(snapshot.playlists.len(), 4);
        assert_eq!(snapshot.total(), 26);
    }

    #[test]
    fn cards_are_derived_per_tab() {
        let snapshot = demo_snapshot();
        assert_eq!(snapshot.cards(LibraryTab::Albums, 100).len(), 6);
        assert_eq!(snapshot.cards(LibraryTab::Artists, 100).len(), 6);
        assert_eq!(snapshot.cards(LibraryTab::Playlists, 100).len(), 4);
        assert_eq!(snapshot.cards(LibraryTab::Albums, 2).len(), 2);

        let album = &snapshot.cards(LibraryTab::Albums, 1)[0];
        assert_eq!(album.kind, CardKind::Album);
        assert_eq!(album.title, "Neon Bloom");
        assert_eq!(album.seed, Rgb8::from_hex("#5B2C8D").unwrap());
    }

    #[test]
    fn cards_carry_artwork_urls_for_real_images() {
        let snapshot = demo_snapshot();
        let album = &snapshot.cards(LibraryTab::Albums, 1)[0];
        assert!(
            album
                .artwork
                .as_deref()
                .is_some_and(|url| url.starts_with("https://is1-ssl.mzstatic.com/")),
            "album cards must expose the Apple artwork URL"
        );
        for card in snapshot
            .cards(LibraryTab::Albums, 10)
            .into_iter()
            .chain(snapshot.cards(LibraryTab::Playlists, 10))
            .chain(snapshot.cards(LibraryTab::Artists, 10))
            .chain(snapshot.cards(LibraryTab::Songs, 10))
        {
            assert!(card.artwork.is_some(), "{} has no artwork URL", card.title);
        }
    }

    #[test]
    fn artwork_seed_drives_card_palette() {
        let snapshot = demo_snapshot();
        let crimson = &snapshot
            .cards(LibraryTab::Albums, 10)
            .into_iter()
            .find(|card| card.id == "a2")
            .unwrap();
        assert_eq!(crimson.seed, Rgb8::from_hex("#A81E43").unwrap());
        assert_ne!(snapshot.hero_seed(), crimson.seed);
    }

    #[test]
    fn search_groups_and_filters_results() {
        let snapshot = demo_snapshot();
        let hits = snapshot.search("nova", 10);
        assert_eq!(hits.query, "nova");
        assert!(!hits.is_empty());
        assert!(
            hits.songs
                .iter()
                .all(|song| song.attributes.artist_name == "Nova Hart")
        );
        assert_eq!(hits.albums.len(), 1);
        assert_eq!(hits.artists.len(), 1);
        assert_eq!(hits.playlists.len(), 1);

        let title_hits = snapshot.search("CRIMSON", 10);
        assert_eq!(title_hits.total(), 1);
        assert_eq!(title_hits.songs[0].attributes.name, "Crimson Tide");

        assert!(snapshot.search("", 10).is_empty());
        assert!(snapshot.search("no such thing", 10).is_empty());
        assert_eq!(snapshot.search("a", 2).songs.len(), 2);
    }

    #[test]
    fn track_rows_expose_formatted_durations() {
        let rows = demo_snapshot().track_rows(3);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].duration_label(), "3:51");

        let mut row = rows[0].clone();
        row.duration_ms = None;
        assert_eq!(row.duration_label(), "--:--");
    }

    #[test]
    fn track_rows_carry_artwork_urls_for_real_thumbnails() {
        let rows = demo_snapshot().track_rows(10);
        assert_eq!(rows.len(), 10);
        for row in &rows {
            assert!(
                row.artwork
                    .as_deref()
                    .is_some_and(|url| url.starts_with("https://is1-ssl.mzstatic.com/")),
                "{} has no artwork URL",
                row.title
            );
        }

        // Search results reuse the same row model, artwork included.
        let hits = demo_snapshot().search("crimson", 5).track_rows(5);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].artwork.is_some());

        // Queued tracks keep the artwork URL the controller resolved.
        let song = demo_snapshot().songs.remove(0);
        let item = am_core::QueueItem::from_song(&song, "us".to_string());
        let queued = TrackRow::from_queue_item(&item);
        assert_eq!(queued.artwork, song.attributes.artwork.map(|art| art.url));
    }

    #[test]
    fn demo_lyrics_are_timed_and_ordered() {
        let lyrics = demo_lyrics("Midnight City Lights");
        assert_eq!(lyrics.lines.len(), 8);
        assert_eq!(lyrics.lines[0].start_ms, 0);
        assert_eq!(lyrics.lines[0].text, "Midnight City Lights — demo lyrics");
        for pair in lyrics.lines.windows(2) {
            assert!(pair[0].end_ms <= pair[1].start_ms);
        }
        assert_eq!(lyrics.active_line_index(9_000), Some(1));
        assert_eq!(lyrics.active_line_index(999_000), None);
    }
}
