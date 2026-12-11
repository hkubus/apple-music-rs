use crate::auth::{AuthProvider, StaticTokenProvider, TokenPair};
use crate::error::{ApiError, Result};
use crate::models::{
    Album, ApiErrorEnvelope, Artist, LyricsResource, MediaItem, Playlist, PlaylistTrackInput,
    ResourceList, SearchResponse, SearchResults, SearchType, Song, Storefront,
};
use crate::ttml::{SyncedLyrics, parse_ttml};
use reqwest::{Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};
use url::Url;

pub const DEFAULT_BASE_URL: &str = "https://api.music.apple.com";
pub const DEFAULT_AMP_API_BASE_URL: &str = "https://amp-api.music.apple.com";

/// Retry and rate-limit backoff configuration for [`AppleMusicClient`].
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: usize,
    pub base_backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_backoff: Duration::from_millis(500),
        }
    }
}

/// Async client for the Apple Music REST API (`api.music.apple.com/v1`).
#[derive(Clone)]
pub struct AppleMusicClient {
    http: reqwest::Client,
    base_url: Url,
    auth: Arc<dyn AuthProvider>,
    retry_policy: RetryPolicy,
}

impl AppleMusicClient {
    /// Create a client using a custom [`AuthProvider`].
    pub fn new(auth: Arc<dyn AuthProvider>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("apple-music-rs/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()?;

        Ok(Self {
            http,
            base_url: Url::parse(DEFAULT_BASE_URL)?,
            auth,
            retry_policy: RetryPolicy::default(),
        })
    }

    /// Convenience constructor for personal-use static tokens.
    pub fn with_tokens(tokens: TokenPair) -> Result<Self> {
        Self::new(Arc::new(StaticTokenProvider::new(tokens)))
    }

    /// Override the API base URL (useful for integration tests and mock servers).
    pub fn with_base_url(mut self, base_url: impl AsRef<str>) -> Result<Self> {
        self.base_url = Url::parse(base_url.as_ref())?;
        Ok(self)
    }

    /// Override the retry/backoff policy.
    pub fn with_retry_policy(mut self, retry_policy: RetryPolicy) -> Self {
        self.retry_policy = retry_policy;
        self
    }

    /// Resolve the authenticated user's storefront (`GET /v1/me/storefront`).
    pub async fn get_user_storefront(&self) -> Result<Storefront> {
        let list: ResourceList<Storefront> = self.get_json("/v1/me/storefront", &[]).await?;
        list.data.into_iter().next().ok_or_else(|| ApiError::ApiResponse {
            status: 200,
            message: "empty storefront list returned".into(),
        })
    }

    /// Search the Apple Music catalog (`GET /v1/catalog/{storefront}/search`).
    pub async fn search_catalog(
        &self,
        storefront: &str,
        term: &str,
        types: &[SearchType],
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<SearchResults> {
        let types_param = if types.is_empty() {
            "songs,albums,artists,playlists".to_string()
        } else {
            types
                .iter()
                .map(|t| t.as_api_str())
                .collect::<Vec<_>>()
                .join(",")
        };

        let mut query = vec![
            ("term".to_string(), term.to_string()),
            ("types".to_string(), types_param),
        ];
        if let Some(limit) = limit {
            query.push(("limit".to_string(), limit.to_string()));
        }
        if let Some(offset) = offset {
            query.push(("offset".to_string(), offset.to_string()));
        }

        let path = format!("/v1/catalog/{storefront}/search");
        let resp: SearchResponse = self.get_json(&path, &query).await?;
        Ok(resp.results)
    }

    /// Fetch songs from the user's library (`GET /v1/me/library/songs`).
    pub async fn get_library_songs(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Song>> {
        let query = pagination_query(limit, offset);
        self.get_json("/v1/me/library/songs", &query).await
    }

    /// Fetch albums from the user's library (`GET /v1/me/library/albums`).
    pub async fn get_library_albums(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Album>> {
        let query = pagination_query(limit, offset);
        self.get_json("/v1/me/library/albums", &query).await
    }

    /// Fetch artists from the user's library (`GET /v1/me/library/artists`).
    pub async fn get_library_artists(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Artist>> {
        let query = pagination_query(limit, offset);
        self.get_json("/v1/me/library/artists", &query).await
    }

    /// Fetch playlists from the user's library (`GET /v1/me/library/playlists`).
    pub async fn get_library_playlists(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Playlist>> {
        let query = pagination_query(limit, offset);
        self.get_json("/v1/me/library/playlists", &query).await
    }

    /// Fetch tracks inside a library playlist (`GET /v1/me/library/playlists/{id}/tracks`).
    pub async fn get_library_playlist_tracks(
        &self,
        playlist_id: &str,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Song>> {
        let query = pagination_query(limit, offset);
        let path = format!("/v1/me/library/playlists/{playlist_id}/tracks");
        self.get_json(&path, &query).await
    }

    /// Fetch tracks inside a catalog playlist (`GET /v1/catalog/{storefront}/playlists/{id}/tracks`).
    pub async fn get_catalog_playlist_tracks(
        &self,
        storefront: &str,
        playlist_id: &str,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Song>> {
        let query = pagination_query(limit, offset);
        let path = format!("/v1/catalog/{storefront}/playlists/{playlist_id}/tracks");
        self.get_json(&path, &query).await
    }

    /// Fetch tracks inside a library album (`GET /v1/me/library/albums/{id}/tracks`).
    pub async fn get_library_album_tracks(
        &self,
        album_id: &str,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Song>> {
        let query = pagination_query(limit, offset);
        let path = format!("/v1/me/library/albums/{album_id}/tracks");
        self.get_json(&path, &query).await
    }

    /// Fetch tracks inside a catalog album (`GET /v1/catalog/{storefront}/albums/{id}/tracks`).
    pub async fn get_catalog_album_tracks(
        &self,
        storefront: &str,
        album_id: &str,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Song>> {
        let query = pagination_query(limit, offset);
        let path = format!("/v1/catalog/{storefront}/albums/{album_id}/tracks");
        self.get_json(&path, &query).await
    }

    /// Fetch a catalog album resource (including editorial notes, genre, release date).
    pub async fn get_catalog_album(&self, storefront: &str, album_id: &str) -> Result<Option<Album>> {
        let path = format!("/v1/catalog/{storefront}/albums/{album_id}");
        let list: ResourceList<Album> = self.get_json(&path, &[]).await?;
        Ok(list.data.into_iter().next())
    }

    /// Fetch the catalog counterpart of a library album (`GET /v1/me/library/albums/{id}/catalog`)
    /// so editorial notes, genres, and release year are available for library albums too.
    pub async fn get_library_album_catalog(&self, album_id: &str) -> Result<Option<Album>> {
        let path = format!("/v1/me/library/albums/{album_id}/catalog");
        let list: ResourceList<Album> = self.get_json(&path, &[]).await?;
        Ok(list.data.into_iter().next())
    }

    /// Fetch a catalog playlist resource (including editorial description).
    pub async fn get_catalog_playlist(
        &self,
        storefront: &str,
        playlist_id: &str,
    ) -> Result<Option<Playlist>> {
        let path = format!("/v1/catalog/{storefront}/playlists/{playlist_id}");
        let list: ResourceList<Playlist> = self.get_json(&path, &[]).await?;
        Ok(list.data.into_iter().next())
    }

    /// Fetch a library playlist resource (including description).
    pub async fn get_library_playlist(&self, playlist_id: &str) -> Result<Option<Playlist>> {
        let path = format!("/v1/me/library/playlists/{playlist_id}");
        let list: ResourceList<Playlist> = self.get_json(&path, &[]).await?;
        Ok(list.data.into_iter().next())
    }

    /// Fetch top songs for a catalog artist (`GET /v1/catalog/{storefront}/artists/{id}/view/top-songs`).
    pub async fn get_catalog_artist_top_songs(
        &self,
        storefront: &str,
        artist_id: &str,
        limit: Option<u32>,
    ) -> Result<ResourceList<Song>> {
        let query = pagination_query(limit, None);
        let path = format!("/v1/catalog/{storefront}/artists/{artist_id}/view/top-songs");
        self.get_json(&path, &query).await
    }

    /// Fetch albums for a library artist (`GET /v1/me/library/artists/{id}/albums`).
    pub async fn get_library_artist_albums(
        &self,
        artist_id: &str,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<Album>> {
        let query = pagination_query(limit, offset);
        let path = format!("/v1/me/library/artists/{artist_id}/albums");
        self.get_json(&path, &query).await
    }

    /// Fetch recently played resources (`GET /v1/me/recent/played`).
    pub async fn get_recently_played(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<MediaItem>> {
        let query = pagination_query(limit, offset);
        self.get_json("/v1/me/recent/played", &query).await
    }

    /// Fetch heavy rotation resources (`GET /v1/me/history/heavy-rotation`).
    pub async fn get_heavy_rotation(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ResourceList<MediaItem>> {
        let query = pagination_query(limit, offset);
        self.get_json("/v1/me/history/heavy-rotation", &query).await
    }

    /// Create a new library playlist (`POST /v1/me/library/playlists`).
    pub async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        tracks: &[PlaylistTrackInput],
    ) -> Result<Playlist> {
        #[derive(Serialize)]
        struct Body<'a> {
            attributes: Attrs<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            relationships: Option<Relationships<'a>>,
        }
        #[derive(Serialize)]
        struct Attrs<'a> {
            name: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            description: Option<&'a str>,
        }
        #[derive(Serialize)]
        struct Relationships<'a> {
            tracks: TracksData<'a>,
        }
        #[derive(Serialize)]
        struct TracksData<'a> {
            data: &'a [PlaylistTrackInput],
        }

        let body = Body {
            attributes: Attrs { name, description },
            relationships: if tracks.is_empty() {
                None
            } else {
                Some(Relationships {
                    tracks: TracksData { data: tracks },
                })
            },
        };

        let list: ResourceList<Playlist> = self
            .send_json(Method::POST, "/v1/me/library/playlists", &[], Some(&body))
            .await?;

        list.data.into_iter().next().ok_or_else(|| ApiError::ApiResponse {
            status: 201,
            message: "empty playlist response".into(),
        })
    }

    /// Append tracks to an existing library playlist (`POST /v1/me/library/playlists/{id}/tracks`).
    pub async fn add_tracks_to_playlist(
        &self,
        playlist_id: &str,
        tracks: &[PlaylistTrackInput],
    ) -> Result<()> {
        #[derive(Serialize)]
        struct Body<'a> {
            data: &'a [PlaylistTrackInput],
        }
        let path = format!("/v1/me/library/playlists/{playlist_id}/tracks");
        let body = Body { data: tracks };
        self.send_empty(Method::POST, &path, &[], Some(&body)).await
    }

    /// Add catalog songs, albums, or playlists to the user's library
    /// (`POST /v1/me/library?ids[songs]=...&ids[albums]=...&ids[playlists]=...`).
    pub async fn add_to_library(
        &self,
        song_ids: &[String],
        album_ids: &[String],
        playlist_ids: &[String],
    ) -> Result<()> {
        let mut query = Vec::new();
        if !song_ids.is_empty() {
            query.push(("ids[songs]".to_string(), song_ids.join(",")));
        }
        if !album_ids.is_empty() {
            query.push(("ids[albums]".to_string(), album_ids.join(",")));
        }
        if !playlist_ids.is_empty() {
            query.push(("ids[playlists]".to_string(), playlist_ids.join(",")));
        }
        if query.is_empty() {
            return Ok(());
        }
        self.send_empty::<()>(Method::POST, "/v1/me/library", &query, None)
            .await
    }

    /// Set a user rating (`1` = favorite, `-1` = dislike) on a catalog or library song
    /// (`PUT /v1/me/ratings/{songs|library-songs}/{id}`).
    pub async fn set_song_rating(&self, song_id: &str, is_library: bool, value: i32) -> Result<()> {
        let kind = if is_library { "library-songs" } else { "songs" };
        self.put_rating(kind, song_id, value).await
    }

    /// Clear the user rating on a catalog or library song
    /// (`DELETE /v1/me/ratings/{songs|library-songs}/{id}`).
    pub async fn delete_song_rating(&self, song_id: &str, is_library: bool) -> Result<()> {
        let kind = if is_library { "library-songs" } else { "songs" };
        let path = format!("/v1/me/ratings/{kind}/{song_id}");
        self.send_empty::<()>(Method::DELETE, &path, &[], None).await
    }

    /// Set a user rating (`1` = favorite, `-1` = dislike) on a catalog or library album
    /// (`PUT /v1/me/ratings/{albums|library-albums}/{id}`).
    pub async fn set_album_rating(
        &self,
        album_id: &str,
        is_library: bool,
        value: i32,
    ) -> Result<()> {
        let kind = if is_library {
            "library-albums"
        } else {
            "albums"
        };
        self.put_rating(kind, album_id, value).await
    }

    /// Clear the user rating on a catalog or library album
    /// (`DELETE /v1/me/ratings/{albums|library-albums}/{id}`).
    pub async fn delete_album_rating(&self, album_id: &str, is_library: bool) -> Result<()> {
        let kind = if is_library {
            "library-albums"
        } else {
            "albums"
        };
        let path = format!("/v1/me/ratings/{kind}/{album_id}");
        self.send_empty::<()>(Method::DELETE, &path, &[], None).await
    }

    async fn put_rating(&self, kind: &str, id: &str, value: i32) -> Result<()> {
        #[derive(Serialize)]
        struct Body<'a> {
            #[serde(rename = "type")]
            resource_type: &'a str,
            attributes: Attrs,
        }
        #[derive(Serialize)]
        struct Attrs {
            value: i32,
        }
        let path = format!("/v1/me/ratings/{kind}/{id}");
        let body = Body {
            resource_type: "rating",
            attributes: Attrs { value },
        };
        self.send_empty(Method::PUT, &path, &[], Some(&body)).await
    }

    /// Fetch similar artists for a catalog artist
    /// (`GET /v1/catalog/{storefront}/artists/{id}/view/similar-artists`).
    pub async fn get_catalog_similar_artists(
        &self,
        storefront: &str,
        artist_id: &str,
        limit: Option<u32>,
    ) -> Result<ResourceList<Artist>> {
        let query = pagination_query(limit, None);
        let path = format!("/v1/catalog/{storefront}/artists/{artist_id}/view/similar-artists");
        self.get_json(&path, &query).await
    }

    /// Fetch similar/related catalog songs for Autoplay:
    /// 1. Tries Apple Music's song radio station (`songs/{id}/station` + `me/stations/next-tracks/{station_id}`).
    /// 2. Falls back to similar artists (`artists/{id}/view/similar-artists`) and their top songs.
    /// 3. Falls back to catalog search for the seed artist.
    pub async fn get_autoplay_songs(
        &self,
        storefront: &str,
        seed_song_id: Option<&str>,
        seed_artist: &str,
        limit: u32,
    ) -> Result<Vec<Song>> {
        let mut songs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        fn push_unique(
            songs: &mut Vec<Song>,
            seen: &mut std::collections::HashSet<String>,
            batch: Vec<Song>,
        ) {
            for s in batch {
                if seen.insert(s.playable_id().to_string()) {
                    songs.push(s);
                }
            }
        }

        // 1. Apple Music's official song-seeded radio station (Infinity Autoplay).
        //    Just like lyrics, `stations/next-tracks` requires `amp-api.music.apple.com`
        //    when using Apple's public web developer token.
        let use_amp = self.base_url.as_str().trim_end_matches('/') == DEFAULT_BASE_URL;
        let amp_url = |rel: &str| {
            if use_amp {
                format!("{DEFAULT_AMP_API_BASE_URL}{rel}")
            } else {
                rel.to_string()
            }
        };

        if let Some(song_id) = seed_song_id.filter(|id| !id.is_empty() && !id.starts_with("i.")) {
            #[derive(serde::Deserialize)]
            struct StationRef {
                id: String,
            }
            let station_path = amp_url(&format!("/v1/catalog/{storefront}/songs/{song_id}/station"));
            let station_id = match self
                .get_json::<ResourceList<StationRef>>(&station_path, &[])
                .await
            {
                Ok(list) => list
                    .data
                    .into_iter()
                    .next()
                    .map(|s| s.id)
                    .unwrap_or_else(|| format!("ra.{song_id}")),
                Err(_) => format!("ra.{song_id}"),
            };

            let next_path = amp_url(&format!("/v1/me/stations/next-tracks/{station_id}"));
            let query = vec![("limit".to_string(), limit.to_string())];
            if let Ok(next_list) = self
                .send_json::<(), ResourceList<Song>>(Method::POST, &next_path, &query, None)
                .await
            {
                push_unique(&mut songs, &mut seen, next_list.data);
            }
        }

        if songs.len() >= 4 {
            return Ok(songs);
        }

        // 2. Similar artists' top songs from the Apple Music catalog.
        let results = self
            .search_catalog(
                storefront,
                seed_artist,
                &[SearchType::Artists, SearchType::Songs],
                Some(limit),
                None,
            )
            .await?;

        if let Some(artist) = results.artists.as_ref().and_then(|a| a.data.first()) {
            if let Ok(similar) = self
                .get_catalog_similar_artists(storefront, &artist.id, Some(6))
                .await
            {
                for sim_artist in similar.data.into_iter().take(5) {
                    if let Ok(top) = self
                        .get_catalog_artist_top_songs(storefront, &sim_artist.id, Some(4))
                        .await
                    {
                        push_unique(&mut songs, &mut seen, top.data);
                    }
                }
            }
            if songs.len() < 6
                && let Ok(top) = self
                    .get_catalog_artist_top_songs(storefront, &artist.id, Some(6))
                    .await
            {
                push_unique(&mut songs, &mut seen, top.data);
            }
        }

        if songs.len() < 4
            && let Some(found) = results.songs
        {
            push_unique(&mut songs, &mut seen, found.data);
        }

        Ok(songs)
    }

    /// Fetch and parse synced TTML lyrics for a catalog song
    /// (`GET /v1/catalog/{storefront}/songs/{song_id}/lyrics`).
    ///
    /// Apple's public web developer JWT requires `amp-api.music.apple.com` for
    /// lyrics entities (`api.music.apple.com` returns 400 Insufficient
    /// Permissions), so when using the default base URL we route lyrics to
    /// `amp-api.music.apple.com`. Custom base URLs (e.g. test mocks) are kept
    /// untouched.
    pub async fn get_song_lyrics(&self, storefront: &str, song_id: &str) -> Result<Option<SyncedLyrics>> {
        let path = if self.base_url.as_str().trim_end_matches('/') == DEFAULT_BASE_URL {
            format!("{DEFAULT_AMP_API_BASE_URL}/v1/catalog/{storefront}/songs/{song_id}/lyrics")
        } else {
            format!("/v1/catalog/{storefront}/songs/{song_id}/lyrics")
        };
        let list: ResourceList<LyricsResource> = match self.get_json(&path, &[]).await {
            Ok(list) => list,
            Err(ApiError::ApiResponse { status: 404, .. }) => return Ok(None),
            Err(err) => return Err(err),
        };
        match list.data.into_iter().next() {
            Some(resource) => Ok(Some(parse_ttml(&resource.attributes.ttml)?)),
            None => Ok(None),
        }
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
    ) -> Result<T> {
        self.send_json::<(), T>(Method::GET, path, query, None).await
    }

    async fn send_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&B>,
    ) -> Result<T> {
        let bytes = self.send_raw(method, path, query, body).await?;
        let parsed = serde_json::from_slice(&bytes)?;
        Ok(parsed)
    }

    async fn send_empty<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&B>,
    ) -> Result<()> {
        let _ = self.send_raw(method, path, query, body).await?;
        Ok(())
    }

    async fn send_raw<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&B>,
    ) -> Result<Vec<u8>> {
        let mut url = self.base_url.join(path)?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
        }

        let mut tokens = self.auth.tokens().await?;
        let mut refreshed = false;
        let mut attempt = 0usize;

        loop {
            debug!(method = %method, url = %url, attempt, "sending Apple Music API request");

            let mut req = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(&tokens.developer_token)
                .header("Origin", "https://music.apple.com")
                .header("Referer", "https://music.apple.com/");

            if let Some(ref user_token) = tokens.music_user_token {
                req = req.header("Music-User-Token", user_token);
            }
            if let Some(payload) = body {
                req = req.json(payload);
            }

            let resp = req.send().await?;
            let status = resp.status();

            if status.is_success() {
                return Ok(resp.bytes().await?.to_vec());
            }

            if status == StatusCode::UNAUTHORIZED {
                if !refreshed {
                    refreshed = true;
                    debug!("received 401; attempting auth token refresh");
                    tokens = self.auth.refresh().await?;
                    continue;
                }
                return Err(ApiError::Unauthorized);
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempt < self.retry_policy.max_retries {
                    let delay = retry_after_delay(resp.headers())
                        .unwrap_or_else(|| backoff_delay(self.retry_policy.base_backoff, attempt));
                    warn!(attempt, delay_ms = delay.as_millis() as u64, "rate limited (429); backing off");
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                    continue;
                }
                return Err(ApiError::RateLimited);
            }

            if status.is_server_error() && attempt < self.retry_policy.max_retries {
                let delay = backoff_delay(self.retry_policy.base_backoff, attempt);
                warn!(status = status.as_u16(), attempt, delay_ms = delay.as_millis() as u64, "transient server error; retrying");
                tokio::time::sleep(delay).await;
                attempt += 1;
                continue;
            }

            let text = resp.text().await.unwrap_or_default();
            let message = extract_error_message(&text);
            return Err(ApiError::ApiResponse {
                status: status.as_u16(),
                message,
            });
        }
    }
}

fn pagination_query(limit: Option<u32>, offset: Option<u32>) -> Vec<(String, String)> {
    let mut query = Vec::new();
    if let Some(limit) = limit {
        query.push(("limit".to_string(), limit.to_string()));
    }
    if let Some(offset) = offset {
        query.push(("offset".to_string(), offset.to_string()));
    }
    query
}

fn retry_after_delay(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let val = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs: u64 = val.trim().parse().ok()?;
    Some(Duration::from_secs(secs))
}

fn backoff_delay(base: Duration, attempt: usize) -> Duration {
    let multiplier = 1u32.checked_shl(attempt as u32).unwrap_or(16);
    base.saturating_mul(multiplier)
}

fn extract_error_message(body: &str) -> String {
    if let Ok(env) = serde_json::from_str::<ApiErrorEnvelope>(body) {
        let details: Vec<String> = env
            .errors
            .into_iter()
            .filter_map(|e| match (e.title, e.detail) {
                (Some(t), Some(d)) => Some(format!("{t}: {d}")),
                (Some(t), None) => Some(t),
                (None, Some(d)) => Some(d),
                (None, None) => None,
            })
            .collect();
        if !details.is_empty() {
            return details.join("; ");
        }
    }
    if body.is_empty() {
        "empty error response".into()
    } else {
        body.to_string()
    }
}
