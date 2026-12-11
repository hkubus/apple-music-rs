//! Reference and testing implementation of [`am_playback::PlaybackBackend`].
//!
//! Demonstrates how to implement a custom backend without touching browser IPC
//! or audio hardware, and provides deterministic controls for unit tests.

use am_playback::{PlaybackBackend, PlaybackError, PlaybackEvent, Result, TrackRef};
use async_trait::async_trait;
use tokio::sync::{RwLock, broadcast};
use tracing::debug;

/// Observable snapshot of [`MockBackend`] state for assertions and debugging.
#[derive(Debug, Clone, PartialEq)]
pub struct MockState {
    pub current_track: Option<TrackRef>,
    pub is_playing: bool,
    pub position_ms: u64,
    pub volume: f32,
    pub is_shutdown: bool,
}

impl Default for MockState {
    fn default() -> Self {
        Self {
            current_track: None,
            is_playing: false,
            position_ms: 0,
            volume: 1.0,
            is_shutdown: false,
        }
    }
}

/// In-memory mock playback backend.
pub struct MockBackend {
    state: RwLock<MockState>,
    events_tx: broadcast::Sender<PlaybackEvent>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackend {
    /// Create a new [`MockBackend`] with default state and an event channel.
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(64);
        Self {
            state: RwLock::new(MockState::default()),
            events_tx,
        }
    }

    /// Inspect the current internal state.
    pub async fn state(&self) -> MockState {
        self.state.read().await.clone()
    }

    /// Simulate the currently playing track finishing naturally.
    pub async fn simulate_track_ended(&self) {
        let mut state = self.state.write().await;
        state.is_playing = false;
        let _ = self.events_tx.send(PlaybackEvent::TrackEnded);
    }

    /// Simulate a backend error event.
    pub fn simulate_error(&self, message: impl Into<String>) {
        let _ = self.events_tx.send(PlaybackEvent::Error(message.into()));
    }
}

#[async_trait]
impl PlaybackBackend for MockBackend {
    async fn play(&self, track: TrackRef) -> Result<()> {
        let mut state = self.state.write().await;
        if state.is_shutdown {
            return Err(PlaybackError::NotReady);
        }
        debug!(track_id = %track.track_id, storefront = %track.storefront, "mock play");
        let _ = self.events_tx.send(PlaybackEvent::Buffering);
        state.current_track = Some(track);
        state.position_ms = 0;
        state.is_playing = true;
        let _ = self.events_tx.send(PlaybackEvent::Position(0));
        let _ = self.events_tx.send(PlaybackEvent::Playing);
        Ok(())
    }

    async fn pause(&self) -> Result<()> {
        let mut state = self.state.write().await;
        if state.is_shutdown {
            return Err(PlaybackError::NotReady);
        }
        state.is_playing = false;
        let _ = self.events_tx.send(PlaybackEvent::Paused);
        Ok(())
    }

    async fn resume(&self) -> Result<()> {
        let mut state = self.state.write().await;
        if state.is_shutdown {
            return Err(PlaybackError::NotReady);
        }
        if state.current_track.is_none() {
            return Err(PlaybackError::InvalidArgument("no track loaded".into()));
        }
        state.is_playing = true;
        let _ = self.events_tx.send(PlaybackEvent::Playing);
        Ok(())
    }

    async fn seek(&self, position_ms: u64) -> Result<()> {
        let mut state = self.state.write().await;
        if state.is_shutdown {
            return Err(PlaybackError::NotReady);
        }
        state.position_ms = position_ms;
        let _ = self.events_tx.send(PlaybackEvent::Position(position_ms));
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> Result<()> {
        if !(0.0..=1.0).contains(&volume) || volume.is_nan() {
            return Err(PlaybackError::InvalidArgument(format!(
                "volume must be in 0.0..=1.0, got {volume}"
            )));
        }
        let mut state = self.state.write().await;
        if state.is_shutdown {
            return Err(PlaybackError::NotReady);
        }
        state.volume = volume;
        Ok(())
    }

    fn events(&self) -> broadcast::Receiver<PlaybackEvent> {
        self.events_tx.subscribe()
    }

    async fn shutdown(&self) -> Result<()> {
        let mut state = self.state.write().await;
        state.is_playing = false;
        state.is_shutdown = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn play_pause_resume_seek_volume_shutdown() {
        let backend = MockBackend::new();
        let mut rx = backend.events();

        let track = TrackRef::catalog("1440833098", "us");
        backend.play(track.clone()).await.unwrap();

        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::Buffering);
        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::Position(0));
        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::Playing);

        backend.seek(42_000).await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::Position(42_000));

        backend.pause().await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::Paused);

        backend.resume().await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::Playing);

        backend.set_volume(0.65).await.unwrap();
        assert!(backend.set_volume(1.5).await.is_err());

        backend.simulate_track_ended().await;
        assert_eq!(rx.recv().await.unwrap(), PlaybackEvent::TrackEnded);

        let snap = backend.state().await;
        assert_eq!(snap.current_track, Some(track));
        assert_eq!(snap.position_ms, 42_000);
        assert!((snap.volume - 0.65).abs() < f32::EPSILON);

        backend.shutdown().await.unwrap();
        assert!(backend.pause().await.is_err());
    }
}
