//! Where a track's audio comes from.
//!
//! The native backend does not talk to Apple's API itself: resolving a
//! [`TrackRef`] into a playable URL needs a developer token and an authenticated
//! session, which belong to `am-api`. Implementations of [`StreamResolver`] bridge
//! the two, so the playback pipeline stays free of authentication concerns and is
//! testable against local files.

use crate::error::{NativeError, Result};
use am_playback::TrackRef;
use async_trait::async_trait;
use std::collections::HashMap;
use url::Url;

/// A resolved audio source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaSource {
    /// An HLS playlist to resolve and stream segment by segment.
    Hls(Url),
    /// A single container file (`mp4`, `m4a`, `mp3`, `flac`, `wav`) read as one unit.
    Container(Url),
}

impl MediaSource {
    /// Classify a URL by its path: `.m3u8` is HLS, everything else is a container.
    pub fn from_url(raw: &str) -> Result<Self> {
        let url = Url::parse(raw).map_err(|err| NativeError::Url {
            value: raw.to_string(),
            reason: err.to_string(),
        })?;
        Ok(Self::from_parsed(url))
    }

    /// Classify an already-parsed URL.
    pub fn from_parsed(url: Url) -> Self {
        if url.path().to_ascii_lowercase().ends_with(".m3u8") {
            MediaSource::Hls(url)
        } else {
            MediaSource::Container(url)
        }
    }

    /// The underlying URL.
    pub fn url(&self) -> &Url {
        match self {
            MediaSource::Hls(url) | MediaSource::Container(url) => url,
        }
    }

    /// File extension used as a demuxer hint, when the URL has one.
    pub fn extension(&self) -> Option<String> {
        let path = self.url().path();
        let name = path.rsplit('/').next()?;
        let (stem, extension) = name.rsplit_once('.')?;
        if stem.is_empty() || extension.is_empty() {
            None
        } else {
            Some(extension.to_ascii_lowercase())
        }
    }
}

/// Resolves a track reference into a [`MediaSource`].
#[async_trait]
pub trait StreamResolver: Send + Sync {
    /// Resolve `track`, or return [`NativeError::Unresolved`] when this resolver
    /// has no source for it.
    async fn resolve(&self, track: &TrackRef) -> Result<MediaSource>;
}

/// Resolver backed by a fixed track-to-URL table.
///
/// Useful for local files, development against captured streams, and tests.
#[derive(Debug, Default, Clone)]
pub struct StaticResolver {
    entries: HashMap<String, MediaSource>,
}

impl StaticResolver {
    /// Create an empty resolver.
    pub fn new() -> Self {
        Self::default()
    }

    /// Map `track_id` to a URL, classified by file extension.
    pub fn insert_url(&mut self, track_id: impl Into<String>, url: &str) -> Result<&mut Self> {
        let source = MediaSource::from_url(url)?;
        self.entries.insert(track_id.into(), source);
        Ok(self)
    }

    /// Map `track_id` to an explicit source.
    pub fn insert(&mut self, track_id: impl Into<String>, source: MediaSource) -> &mut Self {
        self.entries.insert(track_id.into(), source);
        self
    }

    /// Number of registered tracks.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the resolver holds no tracks.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[async_trait]
impl StreamResolver for StaticResolver {
    async fn resolve(&self, track: &TrackRef) -> Result<MediaSource> {
        self.entries
            .get(&track.track_id)
            .cloned()
            .ok_or_else(|| NativeError::Unresolved(track.track_id.clone()))
    }
}

/// Delegating resolver that tries implementations in order.
pub struct ChainResolver {
    resolvers: Vec<std::sync::Arc<dyn StreamResolver>>,
}

impl ChainResolver {
    /// Build a resolver that tries `resolvers` in order until one resolves.
    pub fn new(resolvers: Vec<std::sync::Arc<dyn StreamResolver>>) -> Self {
        Self { resolvers }
    }
}

#[async_trait]
impl StreamResolver for ChainResolver {
    async fn resolve(&self, track: &TrackRef) -> Result<MediaSource> {
        for resolver in &self.resolvers {
            match resolver.resolve(track).await {
                Ok(source) => return Ok(source),
                Err(NativeError::Unresolved(_)) => continue,
                Err(err) => return Err(err),
            }
        }
        Err(NativeError::Unresolved(track.track_id.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_urls_by_extension() {
        assert!(matches!(
            MediaSource::from_url("https://h.test/a/index.m3u8").unwrap(),
            MediaSource::Hls(_)
        ));
        assert!(matches!(
            MediaSource::from_url("https://h.test/a/song.m4a").unwrap(),
            MediaSource::Container(_)
        ));
        assert_eq!(
            MediaSource::from_url("file:///tmp/song.M4A")
                .unwrap()
                .extension()
                .as_deref(),
            Some("m4a")
        );
        assert!(MediaSource::from_url("not-a-url").is_err());
    }

    #[tokio::test]
    async fn static_resolver_resolves_registered_tracks() {
        let mut resolver = StaticResolver::new();
        resolver
            .insert_url("1440833098", "file:///tmp/song.m4a")
            .unwrap();

        let found = resolver
            .resolve(&TrackRef::catalog("1440833098", "us"))
            .await
            .unwrap();
        assert_eq!(found.url().scheme(), "file");

        let missing = resolver.resolve(&TrackRef::catalog("other", "us")).await;
        assert!(matches!(missing, Err(NativeError::Unresolved(_))));
    }

    #[tokio::test]
    async fn chain_resolver_falls_through() {
        let mut first = StaticResolver::new();
        first.insert_url("a", "file:///tmp/a.m4a").unwrap();

        let mut second = StaticResolver::new();
        second.insert_url("b", "file:///tmp/b.m4a").unwrap();

        let chain = ChainResolver::new(vec![
            std::sync::Arc::new(first),
            std::sync::Arc::new(second),
        ]);

        assert!(chain.resolve(&TrackRef::catalog("a", "us")).await.is_ok());
        assert!(chain.resolve(&TrackRef::catalog("b", "us")).await.is_ok());
        assert!(chain.resolve(&TrackRef::catalog("c", "us")).await.is_err());
    }
}
