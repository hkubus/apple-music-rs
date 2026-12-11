//! Local SQLite cache for Apple Music library metadata (songs, albums, artists, playlists).

use crate::error::Result;
use am_api::{Album, Artist, Playlist, Song};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::path::Path;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS sync_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS songs (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    artist_name TEXT NOT NULL,
    album_name TEXT NOT NULL,
    duration_ms INTEGER,
    artwork_url TEXT,
    raw_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS idx_songs_name ON songs(name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_songs_artist ON songs(artist_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_songs_album ON songs(album_name COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS albums (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    artist_name TEXT NOT NULL,
    track_count INTEGER,
    artwork_url TEXT,
    raw_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS idx_albums_name ON albums(name COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS artists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    artwork_url TEXT,
    raw_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS idx_artists_name ON artists(name COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS playlists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    curator_name TEXT,
    artwork_url TEXT,
    raw_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS idx_playlists_name ON playlists(name COLLATE NOCASE);
"#;

/// Row counts for cached library resources.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub songs: usize,
    pub albums: usize,
    pub artists: usize,
    pub playlists: usize,
}

/// SQLite-backed local cache for instant library browsing and offline search.
pub struct LibraryCache {
    conn: Connection,
}

impl LibraryCache {
    /// Open or create a SQLite cache file at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    /// Create an ephemeral in-memory SQLite cache (ideal for unit tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self { conn })
    }

    /// Upsert a batch of library songs in a single transaction.
    pub fn upsert_songs(&mut self, songs: &[Song]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO songs (id, name, artist_name, album_name, duration_ms, artwork_url, raw_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, unixepoch())
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    artist_name = excluded.artist_name,
                    album_name = excluded.album_name,
                    duration_ms = excluded.duration_ms,
                    artwork_url = excluded.artwork_url,
                    raw_json = excluded.raw_json,
                    updated_at = unixepoch()
                "#,
            )?;
            for song in songs {
                let raw = serde_json::to_string(song)?;
                let artwork_url = song.attributes.artwork.as_ref().map(|a| a.url.as_str());
                let duration_ms = song.attributes.duration_in_millis.map(|d| d as i64);
                stmt.execute(params![
                    song.id,
                    song.attributes.name,
                    song.attributes.artist_name,
                    song.attributes.album_name,
                    duration_ms,
                    artwork_url,
                    raw,
                ])?;
            }
        }
        tx.commit()?;
        Ok(songs.len())
    }

    /// Upsert a batch of library albums in a single transaction.
    pub fn upsert_albums(&mut self, albums: &[Album]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO albums (id, name, artist_name, track_count, artwork_url, raw_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, unixepoch())
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    artist_name = excluded.artist_name,
                    track_count = excluded.track_count,
                    artwork_url = excluded.artwork_url,
                    raw_json = excluded.raw_json,
                    updated_at = unixepoch()
                "#,
            )?;
            for album in albums {
                let raw = serde_json::to_string(album)?;
                let artwork_url = album.attributes.artwork.as_ref().map(|a| a.url.as_str());
                let track_count = album.attributes.track_count.map(i64::from);
                stmt.execute(params![
                    album.id,
                    album.attributes.name,
                    album.attributes.artist_name,
                    track_count,
                    artwork_url,
                    raw,
                ])?;
            }
        }
        tx.commit()?;
        Ok(albums.len())
    }

    /// Upsert a batch of library artists in a single transaction.
    pub fn upsert_artists(&mut self, artists: &[Artist]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO artists (id, name, artwork_url, raw_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, unixepoch())
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    artwork_url = excluded.artwork_url,
                    raw_json = excluded.raw_json,
                    updated_at = unixepoch()
                "#,
            )?;
            for artist in artists {
                let raw = serde_json::to_string(artist)?;
                let artwork_url = artist.attributes.artwork.as_ref().map(|a| a.url.as_str());
                stmt.execute(params![artist.id, artist.attributes.name, artwork_url, raw])?;
            }
        }
        tx.commit()?;
        Ok(artists.len())
    }

    /// Upsert a batch of library playlists in a single transaction.
    pub fn upsert_playlists(&mut self, playlists: &[Playlist]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO playlists (id, name, curator_name, artwork_url, raw_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    curator_name = excluded.curator_name,
                    artwork_url = excluded.artwork_url,
                    raw_json = excluded.raw_json,
                    updated_at = unixepoch()
                "#,
            )?;
            for playlist in playlists {
                let raw = serde_json::to_string(playlist)?;
                let artwork_url = playlist.attributes.artwork.as_ref().map(|a| a.url.as_str());
                stmt.execute(params![
                    playlist.id,
                    playlist.attributes.name,
                    playlist.attributes.curator_name,
                    artwork_url,
                    raw,
                ])?;
            }
        }
        tx.commit()?;
        Ok(playlists.len())
    }

    /// List cached songs ordered alphabetically by name.
    pub fn list_songs(&self, limit: usize, offset: usize) -> Result<Vec<Song>> {
        let mut stmt = self.conn.prepare(
            "SELECT raw_json FROM songs ORDER BY name COLLATE NOCASE ASC LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit as i64, offset as i64], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_str(&raw?)?);
        }
        Ok(out)
    }

    /// List cached albums ordered alphabetically by name.
    pub fn list_albums(&self, limit: usize, offset: usize) -> Result<Vec<Album>> {
        let mut stmt = self.conn.prepare(
            "SELECT raw_json FROM albums ORDER BY name COLLATE NOCASE ASC LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit as i64, offset as i64], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_str(&raw?)?);
        }
        Ok(out)
    }

    /// List cached artists ordered alphabetically by name.
    pub fn list_artists(&self, limit: usize, offset: usize) -> Result<Vec<Artist>> {
        let mut stmt = self.conn.prepare(
            "SELECT raw_json FROM artists ORDER BY name COLLATE NOCASE ASC LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit as i64, offset as i64], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_str(&raw?)?);
        }
        Ok(out)
    }

    /// List cached playlists ordered alphabetically by name.
    pub fn list_playlists(&self, limit: usize, offset: usize) -> Result<Vec<Playlist>> {
        let mut stmt = self.conn.prepare(
            "SELECT raw_json FROM playlists ORDER BY name COLLATE NOCASE ASC LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit as i64, offset as i64], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_str(&raw?)?);
        }
        Ok(out)
    }

    /// Case-insensitive substring search across cached songs (title, artist, album).
    pub fn search_songs(&self, query: &str, limit: usize) -> Result<Vec<Song>> {
        let pattern = format!("%{}%", query.trim());
        let mut stmt = self.conn.prepare(
            r#"
            SELECT raw_json FROM songs
            WHERE name LIKE ?1 COLLATE NOCASE
               OR artist_name LIKE ?1 COLLATE NOCASE
               OR album_name LIKE ?1 COLLATE NOCASE
            ORDER BY name COLLATE NOCASE ASC
            LIMIT ?2
            "#,
        )?;
        let rows = stmt.query_map(params![pattern, limit as i64], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_str(&raw?)?);
        }
        Ok(out)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let val = self
            .conn
            .query_row(
                "SELECT value FROM sync_meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn stats(&self) -> Result<CacheStats> {
        Ok(CacheStats {
            songs: self.count_table("songs")?,
            albums: self.count_table("albums")?,
            artists: self.count_table("artists")?,
            playlists: self.count_table("playlists")?,
        })
    }

    fn count_table(&self, table: &str) -> Result<usize> {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        let count: i64 = self.conn.query_row(&sql, [], |row| row.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Clear all cached library tables and metadata.
    pub fn clear(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM songs; DELETE FROM albums; DELETE FROM artists; DELETE FROM playlists; DELETE FROM sync_meta;",
        )?;
        Ok(())
    }
}
