//! Broadcast event bus connecting playback backends, queue state, UI, and MPRIS.

use crate::queue::{QueueItem, RepeatMode};
use am_playback::PlaybackEvent;
use tokio::sync::broadcast;

/// Application-wide events published on [`EventBus`].
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// Raw playback event forwarded from the active [`am_playback::PlaybackBackend`].
    Playback(PlaybackEvent),
    /// The active track changed (or playback stopped with `None`).
    TrackChanged(Option<QueueItem>),
    /// Queue ordering or contents changed.
    QueueChanged,
    /// The queue ran out of tracks after a natural track end; carries the last played item.
    QueueExhausted(Option<QueueItem>),
    /// Output volume changed (`0.0..=1.0`).
    VolumeChanged(f32),
    /// Repeat mode changed.
    RepeatModeChanged(RepeatMode),
    /// Shuffle mode toggled.
    ShuffleChanged(bool),
    /// Local SQLite library cache finished syncing.
    LibrarySynced,
    /// Non-fatal error surfaced for UI display or logging.
    Error(String),
}

/// Multi-producer, multi-consumer async event bus backed by `tokio::sync::broadcast`.
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<AppEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(512)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    /// Publish an event to all current subscribers.
    /// Returns the number of active receivers that received the event.
    pub fn publish(&self, event: AppEvent) -> usize {
        self.tx.send(event).unwrap_or(0)
    }

    /// Subscribe to future events on the bus.
    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.tx.subscribe()
    }
}
