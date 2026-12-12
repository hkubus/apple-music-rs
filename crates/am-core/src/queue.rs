//! Deterministic playback queue state machine (up next, shuffle, repeat, history).

use am_api::Song;
use am_playback::TrackRef;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Repeat behavior when advancing tracks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

impl RepeatMode {
    /// Cycle `Off -> All -> One -> Off`.
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// High-level playback transport state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Playing,
    Paused,
    Buffering,
}

/// An entry in the playback queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    /// Unique monotonic identifier for this queue entry (distinguishes duplicate tracks).
    pub queue_id: u64,
    pub track: TrackRef,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub artwork_url: Option<String>,
}

impl QueueItem {
    /// Build a [`QueueItem`] from an Apple Music API [`Song`].
    ///
    /// Library songs that correspond to an Apple Music catalog track carry a
    /// numeric `playParams.catalogId`; prefer that as a catalog [`TrackRef`] so
    /// `webPlayback` receives `salableAdamId`. Only user-uploaded iCloud
    /// library songs (where `catalogId` is absent) use `TrackRef::library`.
    pub fn from_song(song: &Song, storefront: impl Into<String>) -> Self {
        let storefront = storefront.into();
        let catalog_id = song
            .attributes
            .play_params
            .as_ref()
            .and_then(|p| p.catalog_id.as_deref())
            .filter(|id| !id.trim().is_empty());
        let track = if let Some(catalog_id) = catalog_id {
            TrackRef::catalog(catalog_id.to_string(), storefront)
        } else if song.is_library() {
            TrackRef::library(song.id.clone(), storefront)
        } else {
            TrackRef::catalog(song.playable_id().to_string(), storefront)
        };
        Self {
            queue_id: 0,
            track,
            title: song.attributes.name.clone(),
            artist: song.attributes.artist_name.clone(),
            album: song.attributes.album_name.clone(),
            duration_ms: song.attributes.duration_in_millis,
            artwork_url: song.attributes.artwork.as_ref().map(|a| a.url.clone()),
        }
    }

    /// Convenience constructor for tests and manual queue creation.
    pub fn new(
        track: TrackRef,
        title: impl Into<String>,
        artist: impl Into<String>,
        album: impl Into<String>,
        duration_ms: Option<u64>,
    ) -> Self {
        Self {
            queue_id: 0,
            track,
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            duration_ms,
            artwork_url: None,
        }
    }
}

/// Deterministic queue state machine supporting up-next, shuffle, repeat, and history.
#[derive(Debug, Default)]
pub struct QueueManager {
    items: Vec<QueueItem>,
    original_order: Option<Vec<u64>>,
    current_index: Option<usize>,
    history: Vec<QueueItem>,
    repeat: RepeatMode,
    shuffle: bool,
    next_queue_id: u64,
}

impl QueueManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn assign_id(&mut self, mut item: QueueItem) -> QueueItem {
        self.next_queue_id += 1;
        item.queue_id = self.next_queue_id;
        item
    }

    /// Replace the queue with `tracks` and optionally start at `start_index`.
    pub fn set_tracks(&mut self, tracks: Vec<QueueItem>, start_index: Option<usize>) -> Option<&QueueItem> {
        if let Some(prev) = self.current().cloned()
            && self.history.last().map(|h| &h.track) != Some(&prev.track)
        {
            self.history.push(prev);
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
        self.items = tracks.into_iter().map(|t| self.assign_id(t)).collect();
        self.original_order = None;
        self.shuffle = false;
        self.current_index = if self.items.is_empty() {
            None
        } else {
            Some(start_index.unwrap_or(0).min(self.items.len() - 1))
        };
        self.current()
    }

    /// Insert a track immediately after the currently playing track ("Play Next").
    pub fn enqueue_next(&mut self, track: QueueItem) -> u64 {
        let item = self.assign_id(track);
        let id = item.queue_id;
        let insert_idx = match self.current_index {
            Some(idx) => (idx + 1).min(self.items.len()),
            None => {
                self.current_index = Some(0);
                0
            }
        };
        self.items.insert(insert_idx, item);
        if let Some(ref mut orig) = self.original_order {
            orig.push(id);
        }
        id
    }

    /// Append a track to the end of the queue ("Play Later").
    pub fn enqueue_back(&mut self, track: QueueItem) -> u64 {
        let item = self.assign_id(track);
        let id = item.queue_id;
        self.items.push(item);
        if self.current_index.is_none() {
            self.current_index = Some(0);
        }
        if let Some(ref mut orig) = self.original_order {
            orig.push(id);
        }
        id
    }

    /// Remove the item at `index`, adjusting `current_index` cleanly.
    pub fn remove(&mut self, index: usize) -> Option<QueueItem> {
        if index >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(index);
        if let Some(ref mut orig) = self.original_order {
            orig.retain(|&id| id != removed.queue_id);
        }
        self.current_index = match self.current_index {
            None => None,
            Some(_) if self.items.is_empty() => None,
            Some(cur) if index < cur => Some(cur - 1),
            Some(cur) if index == cur => Some(cur.min(self.items.len() - 1)),
            Some(cur) => Some(cur),
        };
        Some(removed)
    }

    /// Move an item from `from` index to `to` index, preserving the active track.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() || to >= self.items.len() {
            return false;
        }
        if from == to {
            return true;
        }
        let active_id = self.current().map(|i| i.queue_id);
        let item = self.items.remove(from);
        self.items.insert(to, item);
        if let Some(id) = active_id {
            self.current_index = self.items.iter().position(|i| i.queue_id == id);
        }
        true
    }

    /// Clear all queued tracks and reset the active index.
    pub fn clear(&mut self) {
        self.items.clear();
        self.original_order = None;
        self.current_index = None;
        self.shuffle = false;
    }

    /// Remove every queued track after the currently active track.
    pub fn clear_up_next(&mut self) {
        if let Some(cur) = self.current_index {
            let keep = (cur + 1).min(self.items.len());
            let removed_ids: std::collections::HashSet<u64> =
                self.items.drain(keep..).map(|i| i.queue_id).collect();
            if let Some(ref mut orig) = self.original_order {
                orig.retain(|id| !removed_ids.contains(id));
            }
        }
    }

    /// Jump directly to `index` in the queue, recording the previous track in history.
    pub fn jump_to(&mut self, index: usize) -> Option<&QueueItem> {
        if index >= self.items.len() {
            return None;
        }
        if let Some(prev) = self.current().cloned() {
            self.history.push(prev);
        }
        self.current_index = Some(index);
        self.current()
    }

    /// Advance to the next track according to [`RepeatMode`].
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&QueueItem> {
        if self.items.is_empty() {
            self.current_index = None;
            return None;
        }

        let Some(cur) = self.current_index else {
            self.current_index = Some(0);
            return self.current();
        };

        match self.repeat {
            RepeatMode::One => self.current(),
            RepeatMode::Off => {
                self.history.push(self.items[cur].clone());
                if cur + 1 < self.items.len() {
                    self.current_index = Some(cur + 1);
                    self.current()
                } else {
                    self.current_index = None;
                    None
                }
            }
            RepeatMode::All => {
                self.history.push(self.items[cur].clone());
                self.current_index = Some((cur + 1) % self.items.len());
                self.current()
            }
        }
    }

    /// Step backward to the previous track in the queue (or rewind into history at index 0).
    pub fn previous(&mut self) -> Option<&QueueItem> {
        if self.items.is_empty() {
            if let Some(prev) = self.history.pop() {
                let item = self.assign_id(prev);
                self.items.push(item);
                self.current_index = Some(0);
                return self.current();
            }
            self.current_index = None;
            return None;
        }

        let Some(cur) = self.current_index else {
            self.current_index = Some(self.items.len() - 1);
            return self.current();
        };

        if cur > 0 {
            self.current_index = Some(cur - 1);
        } else if self.repeat == RepeatMode::All {
            self.current_index = Some(self.items.len() - 1);
        } else if let Some(prev) = self.history.pop() {
            let item = self.assign_id(prev);
            let id = item.queue_id;
            self.items.insert(0, item);
            if let Some(ref mut orig) = self.original_order {
                orig.insert(0, id);
            }
            self.current_index = Some(0);
        }
        self.current()
    }

    /// Clear recorded playback history.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// Insert `track` as the active track (pushing the previous active track to history)
    /// while preserving all Up Next tracks behind it.
    pub fn play_now_keeping_up_next(&mut self, track: QueueItem) -> Option<&QueueItem> {
        if let Some(prev) = self.current().cloned() {
            self.history.push(prev);
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
        let item = self.assign_id(track);
        let id = item.queue_id;
        let insert_idx = match self.current_index {
            Some(cur) => (cur + 1).min(self.items.len()),
            None => 0,
        };
        self.items.insert(insert_idx, item);
        if let Some(ref mut orig) = self.original_order {
            orig.push(id);
        }
        self.current_index = Some(insert_idx);
        self.current()
    }

    pub fn repeat_mode(&self) -> RepeatMode {
        self.repeat
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn is_shuffled(&self) -> bool {
        self.shuffle
    }

    /// Enable or disable shuffle using OS entropy.
    pub fn set_shuffle(&mut self, enabled: bool) {
        let seed: u64 = rand::random();
        self.set_shuffle_with_seed(enabled, seed);
    }

    /// Enable or disable shuffle using a deterministic RNG seed (great for tests).
    pub fn set_shuffle_with_seed(&mut self, enabled: bool, seed: u64) {
        if self.shuffle == enabled {
            return;
        }
        self.shuffle = enabled;

        if self.items.len() <= 1 {
            self.original_order = enabled.then(|| self.items.iter().map(|i| i.queue_id).collect());
            return;
        }

        if enabled {
            self.original_order = Some(self.items.iter().map(|i| i.queue_id).collect());
            let mut rng = StdRng::seed_from_u64(seed);
            if let Some(cur) = self.current_index {
                let current_item = self.items.remove(cur);
                self.items.shuffle(&mut rng);
                self.items.insert(0, current_item);
                self.current_index = Some(0);
            } else {
                self.items.shuffle(&mut rng);
            }
        } else if let Some(orig_ids) = self.original_order.take() {
            let active_id = self.current().map(|i| i.queue_id);
            let mut by_id: HashMap<u64, QueueItem> =
                self.items.drain(..).map(|i| (i.queue_id, i)).collect();

            for id in orig_ids {
                if let Some(item) = by_id.remove(&id) {
                    self.items.push(item);
                }
            }
            // Append any remaining items (e.g. edge cases) in queue_id order.
            let mut leftovers: Vec<QueueItem> = by_id.into_values().collect();
            leftovers.sort_by_key(|i| i.queue_id);
            self.items.extend(leftovers);

            self.current_index = active_id
                .and_then(|id| self.items.iter().position(|i| i.queue_id == id));
        }
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.current_index.and_then(|idx| self.items.get(idx))
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn items(&self) -> &[QueueItem] {
        &self.items
    }

    /// Slice of items scheduled after the currently playing track.
    pub fn up_next(&self) -> &[QueueItem] {
        match self.current_index {
            Some(idx) if idx + 1 < self.items.len() => &self.items[idx + 1..],
            _ => &[],
        }
    }

    pub fn history(&self) -> &[QueueItem] {
        &self.history
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}
