use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Artwork metadata returned by Apple Music API resources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artwork {
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// URL template containing `{w}` and `{h}` placeholders.
    pub url: String,
    #[serde(default)]
    pub bg_color: Option<String>,
    #[serde(default)]
    pub text_color1: Option<String>,
    #[serde(default)]
    pub text_color2: Option<String>,
    #[serde(default)]
    pub text_color3: Option<String>,
    #[serde(default)]
    pub text_color4: Option<String>,
}

impl Artwork {
    /// Resolve the `{w}` and `{h}` placeholders in the artwork URL template.
    pub fn url_for_size(&self, width: u32, height: u32) -> String {
        self.url
            .replace("{w}", &width.to_string())
            .replace("{h}", &height.to_string())
    }

    /// Resolve a square artwork URL (e.g. `300x300` or `600x600`).
    pub fn square_url(&self, size: u32) -> String {
        self.url_for_size(size, size)
    }
}

/// Play parameters identifying how a catalog or library resource is played.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayParams {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub is_library: Option<bool>,
    #[serde(default)]
    pub catalog_id: Option<String>,
}

/// Editorial description block used on albums and playlists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialNotes {
    #[serde(default)]
    pub standard: Option<String>,
    #[serde(default)]
    pub short: Option<String>,
}

/// Generic paginated list response from `api.music.apple.com/v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceList<T> {
    #[serde(default = "Vec::new")]
    pub data: Vec<T>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub href: Option<String>,
}

/// Storefront resource (`/v1/me/storefront`, `/v1/storefronts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storefront {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    #[serde(default)]
    pub href: Option<String>,
    pub attributes: StorefrontAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorefrontAttributes {
    pub name: String,
    pub default_language_tag: String,
    #[serde(default)]
    pub supported_language_tags: Vec<String>,
    #[serde(default)]
    pub explicit_content_policy: Option<String>,
}

/// Song resource (covers both catalog `songs` and `library-songs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    #[serde(default)]
    pub href: Option<String>,
    pub attributes: SongAttributes,
}

impl Song {
    /// Returns `true` if this song comes from the user's personal library.
    pub fn is_library(&self) -> bool {
        self.resource_type == "library-songs"
            || self
                .attributes
                .play_params
                .as_ref()
                .and_then(|p| p.is_library)
                .unwrap_or(false)
    }

    /// Best-effort playable track ID (prefers catalog ID when available).
    pub fn playable_id(&self) -> &str {
        self.attributes
            .play_params
            .as_ref()
            .and_then(|p| p.catalog_id.as_deref())
            .unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongAttributes {
    pub name: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub album_name: String,
    #[serde(default)]
    pub duration_in_millis: Option<u64>,
    #[serde(default)]
    pub track_number: Option<u32>,
    #[serde(default)]
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default)]
    pub content_rating: Option<String>,
    #[serde(default)]
    pub genre_names: Vec<String>,
    #[serde(default)]
    pub artwork: Option<Artwork>,
    #[serde(default)]
    pub play_params: Option<PlayParams>,
    #[serde(default)]
    pub has_lyrics: Option<bool>,
}

/// Album resource (covers both catalog `albums` and `library-albums`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    #[serde(default)]
    pub href: Option<String>,
    pub attributes: AlbumAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumAttributes {
    pub name: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub genre_names: Vec<String>,
    #[serde(default)]
    pub is_single: Option<bool>,
    #[serde(default)]
    pub is_compilation: Option<bool>,
    #[serde(default)]
    pub artwork: Option<Artwork>,
    #[serde(default)]
    pub editorial_notes: Option<EditorialNotes>,
    #[serde(default)]
    pub play_params: Option<PlayParams>,
}

/// Artist resource (covers both catalog `artists` and `library-artists`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    #[serde(default)]
    pub href: Option<String>,
    pub attributes: ArtistAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistAttributes {
    pub name: String,
    #[serde(default)]
    pub genre_names: Vec<String>,
    #[serde(default)]
    pub artwork: Option<Artwork>,
}

/// Playlist resource (covers both catalog `playlists` and `library-playlists`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    #[serde(default)]
    pub href: Option<String>,
    pub attributes: PlaylistAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistAttributes {
    pub name: String,
    #[serde(default)]
    pub curator_name: Option<String>,
    #[serde(default)]
    pub description: Option<EditorialNotes>,
    #[serde(default)]
    pub can_edit: Option<bool>,
    #[serde(default)]
    pub has_catalog: Option<bool>,
    #[serde(default)]
    pub last_modified_date: Option<String>,
    #[serde(default)]
    pub artwork: Option<Artwork>,
    #[serde(default)]
    pub play_params: Option<PlayParams>,
}

/// Resource types accepted by `/v1/catalog/{storefront}/search`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchType {
    Songs,
    Albums,
    Artists,
    Playlists,
}

impl SearchType {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Songs => "songs",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Playlists => "playlists",
        }
    }
}

/// Wrapper returned by `/v1/catalog/{storefront}/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResponse {
    #[serde(default)]
    pub results: SearchResults,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    #[serde(default)]
    pub songs: Option<ResourceList<Song>>,
    #[serde(default)]
    pub albums: Option<ResourceList<Album>>,
    #[serde(default)]
    pub artists: Option<ResourceList<Artist>>,
    #[serde(default)]
    pub playlists: Option<ResourceList<Playlist>>,
}

/// Polymorphic resource returned by recently played / heavy rotation endpoints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    #[serde(default)]
    pub href: Option<String>,
    #[serde(default)]
    pub attributes: HashMap<String, serde_json::Value>,
}

impl MediaItem {
    pub fn name(&self) -> Option<&str> {
        self.attributes.get("name").and_then(|v| v.as_str())
    }

    pub fn artist_name(&self) -> Option<&str> {
        self.attributes.get("artistName").and_then(|v| v.as_str())
    }
}

/// Lyrics resource returned by `/v1/catalog/{storefront}/songs/{id}/lyrics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsResource {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    pub attributes: LyricsAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsAttributes {
    pub ttml: String,
    #[serde(default)]
    pub play_params: Option<PlayParams>,
}

/// Track reference payload used when adding items to a library playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistTrackInput {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
}

impl PlaylistTrackInput {
    pub fn catalog_song(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            resource_type: "songs".into(),
        }
    }

    pub fn library_song(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            resource_type: "library-songs".into(),
        }
    }
}

/// User rating resource returned by `/v1/me/ratings/{type}/{id}`.
///
/// Apple Music encodes favorites as `value = 1` and dislikes as `value = -1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rating {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    pub attributes: RatingAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatingAttributes {
    pub value: i32,
}

/// Apple Music error response body shape.
#[derive(Debug, Deserialize)]
pub(crate) struct ApiErrorEnvelope {
    #[serde(default)]
    pub errors: Vec<ApiErrorDetail>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ApiErrorDetail {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}
