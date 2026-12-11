//! Async Apple Music REST API client (`api.music.apple.com/v1`).

pub mod auth;
pub mod client;
pub mod dev_token;
pub mod error;
pub mod models;
pub mod ttml;

pub use auth::{AuthProvider, StaticTokenProvider, TokenPair};
pub use client::{AppleMusicClient, DEFAULT_BASE_URL, RetryPolicy};
pub use dev_token::{
    APPLE_MUSIC_WEB_URL, fetch_web_developer_token, fetch_web_developer_token_from,
};
pub use error::{ApiError, Result};
pub use models::{
    Album, AlbumAttributes, Artist, ArtistAttributes, Artwork, EditorialNotes, LyricsAttributes,
    LyricsResource, MediaItem, PlayParams, Playlist, PlaylistAttributes, PlaylistTrackInput,
    Rating, RatingAttributes, ResourceList, SearchResponse, SearchResults, SearchType, Song,
    SongAttributes, Storefront, StorefrontAttributes,
};
pub use ttml::{LyricLine, SyncedLyrics, parse_ttml, parse_ttml_timestamp};
