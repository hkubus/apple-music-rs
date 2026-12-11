//! Disk cache for downloaded album/playlist artwork thumbnails.

use crate::error::Result;
use am_api::Artwork;
use std::fs;
use std::path::{Path, PathBuf};

/// Simple deterministic disk cache for artwork thumbnails.
#[derive(Debug, Clone)]
pub struct ArtworkCache {
    dir: PathBuf,
}

impl ArtworkCache {
    /// Open (and create if missing) an artwork disk cache directory.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Deterministic file path for a resolved artwork URL.
    pub fn path_for_url(&self, url: &str) -> PathBuf {
        let hash = fnv1a_64(url.as_bytes());
        let ext = url
            .rsplit('.')
            .next()
            .filter(|e| matches!(*e, "jpg" | "jpeg" | "png" | "webp"))
            .unwrap_or("jpg");
        self.dir.join(format!("{hash:016x}.{ext}"))
    }

    /// Return the cached file path if already present on disk.
    pub fn get_cached(&self, url: &str) -> Option<PathBuf> {
        let path = self.path_for_url(url);
        path.exists().then_some(path)
    }

    /// Write raw image bytes into the cache and return the stored file path.
    pub fn put(&self, url: &str, bytes: &[u8]) -> Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let path = self.path_for_url(url);
        fs::write(&path, bytes)?;
        Ok(path)
    }

    /// Fetch an [`Artwork`] thumbnail at `size x size` if not already cached on disk.
    pub async fn fetch_or_cached(
        &self,
        http: &reqwest::Client,
        artwork: &Artwork,
        size: u32,
    ) -> Result<PathBuf> {
        let url = artwork.square_url(size);
        if let Some(path) = self.get_cached(&url) {
            return Ok(path);
        }
        let bytes = http.get(&url).send().await?.error_for_status()?.bytes().await?;
        self.put(&url, &bytes)
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
