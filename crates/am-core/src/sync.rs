//! Paginated library sync from the Apple Music API into the local SQLite cache.
//!
//! Each helper walks the Apple Music `next` pagination cursor by bumping `offset`
//! by the number of resources returned per page, so partial/final pages are
//! handled without relying on a fixed page size. A caller-supplied `max_items`
//! caps the walk for throwaway or preview syncs.

use crate::cache::LibraryCache;
use crate::error::Result;
use am_api::{ApiError, AppleMusicClient, ResourceList};
use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

/// Page size requested from the Apple Music API when the caller does not cap
/// the number of items explicitly.
pub const DEFAULT_PAGE_SIZE: u32 = 100;

/// Key used for the sync timestamp in the cache's `sync_meta` table.
pub const LAST_SYNC_META_KEY: &str = "last_sync";

/// Number of resources written to the cache by [`sync_all`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub songs: usize,
    pub albums: usize,
    pub artists: usize,
    pub playlists: usize,
}

impl SyncSummary {
    /// Total number of resources cached across all sections.
    pub fn total(&self) -> usize {
        self.songs + self.albums + self.artists + self.playlists
    }
}

/// Walk a paginated library endpoint until it is exhausted or `max_items` is hit.
async fn collect_pages<T, F, Fut>(
    fetch: F,
    page_size: u32,
    max_items: Option<usize>,
) -> std::result::Result<Vec<T>, ApiError>
where
    F: Fn(u32, u32) -> Fut,
    Fut: Future<Output = std::result::Result<ResourceList<T>, ApiError>>,
{
    let page_size = page_size.max(1);
    let mut items: Vec<T> = Vec::new();
    let mut offset = 0u32;

    loop {
        let limit = match max_items {
            Some(max) => {
                if items.len() >= max {
                    break;
                }
                page_size.min((max - items.len()) as u32)
            }
            None => page_size,
        };
        if limit == 0 {
            break;
        }

        let resp = fetch(limit, offset).await?;
        if resp.data.is_empty() {
            break;
        }

        let has_next = resp.next.is_some();
        offset += resp.data.len() as u32;
        items.extend(resp.data);

        if !has_next {
            break;
        }
    }

    if let Some(max) = max_items {
        items.truncate(max);
    }
    Ok(items)
}

/// Sync the user's library songs into `cache`, returning the number written.
pub async fn sync_songs(
    client: &AppleMusicClient,
    cache: &mut LibraryCache,
    max_items: Option<usize>,
) -> Result<usize> {
    let songs = collect_pages(
        |limit, offset| async move { client.get_library_songs(Some(limit), Some(offset)).await },
        DEFAULT_PAGE_SIZE,
        max_items,
    )
    .await?;
    cache.upsert_songs(&songs)
}

/// Sync the user's library albums into `cache`, returning the number written.
pub async fn sync_albums(
    client: &AppleMusicClient,
    cache: &mut LibraryCache,
    max_items: Option<usize>,
) -> Result<usize> {
    let albums = collect_pages(
        |limit, offset| async move { client.get_library_albums(Some(limit), Some(offset)).await },
        DEFAULT_PAGE_SIZE,
        max_items,
    )
    .await?;
    cache.upsert_albums(&albums)
}

/// Sync the user's library artists into `cache`, returning the number written.
pub async fn sync_artists(
    client: &AppleMusicClient,
    cache: &mut LibraryCache,
    max_items: Option<usize>,
) -> Result<usize> {
    let artists = collect_pages(
        |limit, offset| async move { client.get_library_artists(Some(limit), Some(offset)).await },
        DEFAULT_PAGE_SIZE,
        max_items,
    )
    .await?;
    cache.upsert_artists(&artists)
}

/// Sync the user's library playlists into `cache`, returning the number written.
pub async fn sync_playlists(
    client: &AppleMusicClient,
    cache: &mut LibraryCache,
    max_items: Option<usize>,
) -> Result<usize> {
    let playlists = collect_pages(
        |limit, offset| async move {
            client
                .get_library_playlists(Some(limit), Some(offset))
                .await
        },
        DEFAULT_PAGE_SIZE,
        max_items,
    )
    .await?;
    cache.upsert_playlists(&playlists)
}

/// Sync all four library sections and record the `last_sync` timestamp.
///
/// `max_per_section` caps each section independently; pass `None` to sync the
/// whole library.
pub async fn sync_all(
    client: &AppleMusicClient,
    cache: &mut LibraryCache,
    max_per_section: Option<usize>,
) -> Result<SyncSummary> {
    let songs = sync_songs(client, cache, max_per_section).await?;
    let albums = sync_albums(client, cache, max_per_section).await?;
    let artists = sync_artists(client, cache, max_per_section).await?;
    let playlists = sync_playlists(client, cache, max_per_section).await?;

    cache.set_meta(LAST_SYNC_META_KEY, &unix_timestamp())?;

    Ok(SyncSummary {
        songs,
        albums,
        artists,
        playlists,
    })
}

fn unix_timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}
