//! MPRIS `Metadata` (`a{sv}`) construction and artwork URI helpers.

use am_core::QueueItem;
use std::collections::HashMap;
use std::path::Path;
use zbus::zvariant::{ObjectPath, Value};

/// Metadata key holding the track's D-Bus object path.
pub const MPRIS_TRACK_ID: &str = "mpris:trackid";
/// Metadata key holding the track length in microseconds.
pub const MPRIS_LENGTH: &str = "mpris:length";
/// Metadata key holding the artwork URI.
pub const MPRIS_ART_URL: &str = "mpris:artUrl";
/// Metadata key holding the track title.
pub const XESAM_TITLE: &str = "xesam:title";
/// Metadata key holding the track artists.
pub const XESAM_ARTIST: &str = "xesam:artist";
/// Metadata key holding the album name.
pub const XESAM_ALBUM: &str = "xesam:album";

/// Object path reported when nothing is playing (MPRIS convention).
pub const NO_TRACK_PATH: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// Prefix used for per-track object paths.
pub const TRACK_PATH_PREFIX: &str = "/org/mpris/MediaPlayer2/Track";

/// Turn a cached local artwork path or an `http(s)://` / `file://` URL into a
/// value usable in the MPRIS `mpris:artUrl` field.
///
/// Relative paths and empty strings yield `None` because MPRIS clients cannot
/// resolve them.
pub fn artwork_uri(local_path_or_url: impl AsRef<str>) -> Option<String> {
    let raw = local_path_or_url.as_ref().trim();
    if raw.is_empty() {
        return None;
    }

    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("file://")
    {
        return Some(raw.to_owned());
    }

    let path = Path::new(raw);
    if !path.is_absolute() {
        return None;
    }

    url::Url::from_file_path(path)
        .ok()
        .map(|url| url.to_string())
}

/// Build a valid MPRIS track object path for an Apple Music track identifier.
///
/// D-Bus object path elements are restricted to `[A-Za-z0-9_]` and may not
/// start with a digit, so the identifier is sanitized and, when needed,
/// prefixed to keep the resulting path valid.
pub fn track_object_path(track_id: &str) -> String {
    let mut element: String = track_id
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect();

    if element.is_empty() {
        return NO_TRACK_PATH.to_owned();
    }
    if element.starts_with(|ch: char| ch.is_ascii_digit()) {
        element.insert_str(0, "id_");
    }

    let path = format!("{TRACK_PATH_PREFIX}/{element}");
    if ObjectPath::try_from(path.as_str()).is_ok() {
        path
    } else {
        // Cannot happen for sanitized identifiers, but never publish an invalid path.
        NO_TRACK_PATH.to_owned()
    }
}

/// Track fields exposed through the MPRIS `Metadata` property.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackMetadata {
    /// Apple Music track identifier (empty when nothing is playing).
    pub track_id: String,
    /// Track duration in microseconds.
    pub length_us: Option<i64>,
    /// Artwork URI (`file://` for cached thumbnails, otherwise the remote URL).
    pub art_url: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

impl TrackMetadata {
    /// Build metadata for a queue entry.
    pub fn from_queue_item(item: &QueueItem) -> Self {
        Self {
            track_id: item.track.track_id.clone(),
            length_us: item.duration_ms.map(|ms| (ms as i64).saturating_mul(1_000)),
            art_url: item.artwork_url.as_deref().and_then(artwork_uri),
            title: non_empty(&item.title),
            artist: non_empty(&item.artist),
            album: non_empty(&item.album),
        }
    }

    /// `mpris:trackid` object path for the current track.
    pub fn track_path(&self) -> String {
        if self.track_id.is_empty() {
            NO_TRACK_PATH.to_owned()
        } else {
            track_object_path(&self.track_id)
        }
    }

    /// Render the metadata as the `a{sv}` map published over D-Bus.
    pub fn to_value_map(&self) -> HashMap<String, Value<'static>> {
        let mut map: HashMap<String, Value<'static>> = HashMap::new();

        // `track_path` only ever returns validated paths, so this is safe.
        let track_path = ObjectPath::from_string_unchecked(self.track_path());
        map.insert(MPRIS_TRACK_ID.to_owned(), Value::from(track_path));

        if let Some(length_us) = self.length_us {
            map.insert(MPRIS_LENGTH.to_owned(), Value::from(length_us));
        }
        if let Some(art_url) = &self.art_url {
            map.insert(MPRIS_ART_URL.to_owned(), Value::from(art_url.clone()));
        }
        if let Some(title) = &self.title {
            map.insert(XESAM_TITLE.to_owned(), Value::from(title.clone()));
        }
        if let Some(artist) = &self.artist {
            // `xesam:artist` is `as` (a list of artists).
            map.insert(XESAM_ARTIST.to_owned(), Value::from(vec![artist.clone()]));
        }
        if let Some(album) = &self.album {
            map.insert(XESAM_ALBUM.to_owned(), Value::from(album.clone()));
        }

        map
    }
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
