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
        let path_part = url.split('?').next().unwrap_or(url);
        let ext = path_part
            .rsplit('.')
            .next()
            .filter(|e| matches!(*e, "jpg" | "jpeg" | "png" | "webp"))
            .unwrap_or("jpg");
        self.dir.join(format!("{hash:016x}.{ext}"))
    }

    /// Return the cached file path if already present on disk (checking common extensions).
    pub fn get_cached(&self, url: &str) -> Option<PathBuf> {
        let primary = self.path_for_url(url);
        if primary.exists() {
            return Some(primary);
        }
        let hash = fnv1a_64(url.as_bytes());
        for ext in ["jpg", "png", "webp"] {
            let candidate = self.dir.join(format!("{hash:016x}.{ext}"));
            if candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }

    /// Write raw image bytes into the cache using the actual image format extension.
    pub fn put(&self, url: &str, bytes: &[u8]) -> Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let hash = fnv1a_64(url.as_bytes());
        let ext = detect_image_ext(bytes).unwrap_or_else(|| {
            let path_part = url.split('?').next().unwrap_or(url);
            path_part
                .rsplit('.')
                .next()
                .filter(|e| matches!(*e, "jpg" | "jpeg" | "png" | "webp"))
                .unwrap_or("jpg")
        });
        let path = self.dir.join(format!("{hash:016x}.{ext}"));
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

fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else {
        None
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
