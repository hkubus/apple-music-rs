//! Playback orchestration: binds a [`PlaybackBackend`] to the queue state machine
//! and the application event bus.
//!
//! [`PlaybackController`] owns the "what plays next" policy: it forwards transport
//! commands to the backend, mirrors backend events onto the [`EventBus`], and
//! advances the queue when a track ends naturally (honouring [`RepeatMode`]).

use crate::error::{CoreError, Result};
use crate::events::{AppEvent, EventBus};
use crate::queue::{PlaybackStatus, QueueItem, QueueManager, RepeatMode};
use am_playback::{PlaybackBackend, PlaybackError, PlaybackEvent};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tokio::task::JoinHandle;
use tracing::{debug, warn};

/// Point-in-time view of playback, queue, and transport state.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackSnapshot {
    pub status: PlaybackStatus,
    pub current: Option<QueueItem>,
    pub current_index: Option<usize>,
    pub position_ms: u64,
    pub volume: f32,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub queue_len: usize,
    pub up_next: Vec<QueueItem>,
    pub history: Vec<QueueItem>,
}

/// Coordinates a [`PlaybackBackend`], the queue, and the event bus.
pub struct PlaybackController {
    inner: Arc<Inner>,
}

struct Inner {
    backend: Arc<dyn PlaybackBackend>,
    bus: EventBus,
    queue: AsyncMutex<QueueManager>,
    status: AsyncMutex<PlaybackStatus>,
    position_ms: AtomicU64,
    volume: AtomicU32,
    switch_gen: AtomicU64,
    shutting_down: AtomicBool,
    event_task: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let task = self
            .event_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(task) = task {
            task.abort();
        }
    }
}

impl PlaybackController {
    /// Create a controller and start its background playback-event loop.
    ///
    /// Must be called from within a Tokio runtime, because the event loop runs as
    /// a spawned task. The task holds only a [`Weak`] reference, so dropping the
    /// controller stops it.
    pub fn new(backend: Arc<dyn PlaybackBackend>, bus: EventBus) -> Self {
        // Subscribe before spawning: the broadcast channel does not replay, so a
        // receiver created inside the task would drop events emitted in between.
        let events = backend.events();
        let inner = Arc::new(Inner {
            backend,
            bus,
            queue: AsyncMutex::new(QueueManager::new()),
            status: AsyncMutex::new(PlaybackStatus::Stopped),
            position_ms: AtomicU64::new(0),
            volume: AtomicU32::new(1.0f32.to_bits()),
            switch_gen: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            event_task: Mutex::new(None),
        });

        let task = tokio::spawn(run_event_loop(Arc::downgrade(&inner), events));
        *inner
            .event_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(task);

        Self { inner }
    }

    /// Replace the queue with `items` and start playback at `start_index`.
    ///
    /// Returns the track that started playing, or `None` when `items` was empty.
    pub async fn play_queue(
        &self,
        items: Vec<QueueItem>,
        start_index: usize,
    ) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let start = {
            let mut queue = self.inner.queue.lock().await;
            queue.set_tracks(items, Some(start_index)).cloned()
        };
        self.inner.bus.publish(AppEvent::QueueChanged);
        self.inner.switch_to(start).await
    }

    /// Replace the queue with `items` without starting playback.
    ///
    /// Publishes [`AppEvent::QueueChanged`] and [`AppEvent::TrackChanged`] so the
    /// UI reflects the new queue and selection, but leaves the transport stopped.
    /// Used on app boot to seed a queue that is ready to be played.
    ///
    /// Returns the selected entry, or `None` when `items` was empty.
    pub async fn set_queue(
        &self,
        items: Vec<QueueItem>,
        start_index: Option<usize>,
    ) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let selected = {
            let mut queue = self.inner.queue.lock().await;
            queue.set_tracks(items, start_index).cloned()
        };
        self.inner.bus.publish(AppEvent::QueueChanged);
        self.inner
            .bus
            .publish(AppEvent::TrackChanged(selected.clone()));
        Ok(selected)
    }

    /// Jump to `index` in the queue and start playing it.
    ///
    /// Accepts the result of [`PlaybackController::set_queue`] and other queue
    /// producing calls. Publishes [`AppEvent::QueueChanged`] before switching the
    /// active track.
    pub async fn jump_to(&self, index: usize) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let target = { self.inner.queue.lock().await.jump_to(index).cloned() };
        self.inner.bus.publish(AppEvent::QueueChanged);
        self.inner.switch_to(target).await
    }

    /// Subscribe to the application event bus.
    pub fn events(&self) -> broadcast::Receiver<AppEvent> {
        self.inner.bus.subscribe()
    }

    /// Borrow the application event bus shared with this controller.
    pub fn bus(&self) -> &EventBus {
        &self.inner.bus
    }

    /// (Re)start the track currently selected in the queue.
    pub async fn play_current(&self) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let current = self.inner.queue.lock().await.current().cloned();
        self.inner.switch_to(current).await
    }

    /// Pause the active track.
    pub async fn pause(&self) -> Result<()> {
        self.inner.backend.pause().await?;
        self.inner.set_status(PlaybackStatus::Paused).await;
        Ok(())
    }

    /// Resume the active track from its current position.
    pub async fn resume(&self) -> Result<()> {
        self.inner.backend.resume().await?;
        self.inner.set_status(PlaybackStatus::Playing).await;
        Ok(())
    }

    /// Pause when playing, resume when paused, and start the queue when stopped.
    pub async fn toggle_play_pause(&self) -> Result<()> {
        match self.inner.status().await {
            PlaybackStatus::Playing | PlaybackStatus::Buffering => self.pause().await,
            PlaybackStatus::Paused => self.resume().await,
            PlaybackStatus::Stopped => self.play_current().await.map(|_| ()),
        }
    }

    /// Skip forward. `RepeatMode::One` does not block an explicit skip.
    #[allow(clippy::should_implement_trait)]
    pub async fn next(&self) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let next = {
            let mut queue = self.inner.queue.lock().await;
            skip_forward(&mut queue)
        };
        self.inner.switch_to(next).await
    }

    /// Skip backward, wrapping to the end of the queue under `RepeatMode::All`.
    pub async fn previous(&self) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let previous = { self.inner.queue.lock().await.previous().cloned() };
        self.inner.switch_to(previous).await
    }

    /// Seek within the active track.
    pub async fn seek(&self, position_ms: u64) -> Result<()> {
        self.inner.backend.seek(position_ms).await?;
        self.inner.position_ms.store(position_ms, Ordering::SeqCst);
        Ok(())
    }

    /// Set output volume (`0.0..=1.0`).
    pub async fn set_volume(&self, volume: f32) -> Result<()> {
        self.inner.backend.set_volume(volume).await?;
        self.inner.volume.store(volume.to_bits(), Ordering::SeqCst);
        self.inner.bus.publish(AppEvent::VolumeChanged(volume));
        Ok(())
    }

    /// Change repeat behavior for automatic track advancement.
    pub async fn set_repeat(&self, mode: RepeatMode) -> Result<()> {
        self.inner.queue.lock().await.set_repeat(mode);
        self.inner.bus.publish(AppEvent::RepeatModeChanged(mode));
        Ok(())
    }

    /// Enable or disable queue shuffling.
    pub async fn set_shuffle(&self, enabled: bool) -> Result<()> {
        self.inner.queue.lock().await.set_shuffle(enabled);
        self.inner.bus.publish(AppEvent::ShuffleChanged(enabled));
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(())
    }

    /// Insert `item` right after the active track ("Play Next").
    pub async fn enqueue_next(&self, item: QueueItem) -> Result<u64> {
        let id = self.inner.queue.lock().await.enqueue_next(item);
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(id)
    }

    /// Insert `items` right after the active track in order ("Play Next").
    pub async fn enqueue_many_next(&self, items: Vec<QueueItem>) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        {
            let mut queue = self.inner.queue.lock().await;
            for item in items.into_iter().rev() {
                queue.enqueue_next(item);
            }
        }
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(())
    }

    /// Append `item` to the end of the queue ("Play Later").
    pub async fn enqueue_back(&self, item: QueueItem) -> Result<u64> {
        let id = self.inner.queue.lock().await.enqueue_back(item);
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(id)
    }

    /// Append `items` to the end of the queue in order ("Add to Queue").
    pub async fn enqueue_many_back(&self, items: Vec<QueueItem>) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        {
            let mut queue = self.inner.queue.lock().await;
            for item in items {
                queue.enqueue_back(item);
            }
        }
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(())
    }

    /// Remove the queue entry at `index`.
    pub async fn remove_from_queue(&self, index: usize) -> Result<Option<QueueItem>> {
        let removed = self.inner.queue.lock().await.remove(index);
        if removed.is_some() {
            self.inner.bus.publish(AppEvent::QueueChanged);
        }
        Ok(removed)
    }

    /// Move a queue entry from `from` to `to`, keeping the active track intact.
    pub async fn move_queue_item(&self, from: usize, to: usize) -> Result<bool> {
        let moved = self.inner.queue.lock().await.move_item(from, to);
        if moved {
            self.inner.bus.publish(AppEvent::QueueChanged);
        }
        Ok(moved)
    }

    /// Remove all tracks scheduled after the currently playing track.
    pub async fn clear_up_next(&self) -> Result<()> {
        self.inner.queue.lock().await.clear_up_next();
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(())
    }

    /// Clear the entire playback queue.
    pub async fn clear_queue(&self) -> Result<()> {
        self.inner.queue.lock().await.clear();
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(())
    }

    /// Clear recorded playback history.
    pub async fn clear_history(&self) -> Result<()> {
        self.inner.queue.lock().await.clear_history();
        self.inner.bus.publish(AppEvent::QueueChanged);
        Ok(())
    }

    /// Play `item` immediately while keeping all currently queued Up Next tracks intact.
    pub async fn play_now_keeping_up_next(&self, item: QueueItem) -> Result<Option<QueueItem>> {
        self.ensure_running()?;
        let target = {
            self.inner
                .queue
                .lock()
                .await
                .play_now_keeping_up_next(item)
                .cloned()
        };
        self.inner.bus.publish(AppEvent::QueueChanged);
        self.inner.switch_to(target).await
    }

    /// Capture the current transport, queue, and volume state.
    pub async fn snapshot(&self) -> PlaybackSnapshot {
        let status = self.inner.status().await;
        let queue = self.inner.queue.lock().await;

        PlaybackSnapshot {
            status,
            current: queue.current().cloned(),
            current_index: queue.current_index(),
            position_ms: self.inner.position_ms.load(Ordering::SeqCst),
            volume: self.inner.volume(),
            repeat: queue.repeat_mode(),
            shuffle: queue.is_shuffled(),
            queue_len: queue.len(),
            up_next: queue.up_next().to_vec(),
            history: queue.history().to_vec(),
        }
    }

    /// Stop playback, tear down the backend, and stop forwarding events.
    pub async fn shutdown(&self) -> Result<()> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        let result = self.inner.backend.shutdown().await;

        let task = self
            .inner
            .event_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(task) = task {
            task.abort();
        }

        self.inner.set_status(PlaybackStatus::Stopped).await;
        result.map_err(CoreError::from)
    }

    fn ensure_running(&self) -> Result<()> {
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(CoreError::Playback(PlaybackError::NotReady));
        }
        Ok(())
    }
}

impl Inner {
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::SeqCst))
    }

    async fn status(&self) -> PlaybackStatus {
        *self.status.lock().await
    }

    async fn set_status(&self, status: PlaybackStatus) {
        *self.status.lock().await = status;
    }

    /// Start `item`, or stop playback when the queue produced nothing.
    async fn switch_to(&self, item: Option<QueueItem>) -> Result<Option<QueueItem>> {
        let epoch = self.switch_gen.fetch_add(1, Ordering::SeqCst) + 1;
        match item {
            Some(item) => {
                self.start_item(item.clone(), epoch).await?;
                Ok(Some(item))
            }
            None => {
                self.stop().await;
                Ok(None)
            }
        }
    }

    async fn start_item(&self, item: QueueItem, epoch: u64) -> Result<()> {
        self.position_ms.store(0, Ordering::SeqCst);

        if let Err(err) = self.backend.play(item.track.clone()).await {
            if self.switch_gen.load(Ordering::SeqCst) != epoch {
                return Ok(());
            }
            warn!(track = %item.title, error = %err, "failed to start queued track");
            let message = format!("failed to play {}: {err}", item.title);
            self.set_status(PlaybackStatus::Stopped).await;
            self.bus.publish(AppEvent::Error(message));
            return Err(CoreError::Playback(err));
        }

        if self.switch_gen.load(Ordering::SeqCst) != epoch {
            debug!(track = %item.title, "ignoring superseded track start");
            return Ok(());
        }

        debug!(track = %item.title, "started queued track");
        self.set_status(PlaybackStatus::Playing).await;
        self.bus.publish(AppEvent::TrackChanged(Some(item)));
        self.prefetch_upcoming().await;
        Ok(())
    }

    /// Ask the backend to warm the next queued track in the background so
    /// manual Next clicks and track-end transitions are near-instant.
    async fn prefetch_upcoming(&self) {
        let next_track = {
            let queue = self.queue.lock().await;
            queue
                .up_next()
                .first()
                .map(|item| item.track.clone())
                .or_else(|| {
                    (queue.repeat_mode() == RepeatMode::All)
                        .then(|| queue.items().first().map(|item| item.track.clone()))
                        .flatten()
                })
        };
        if let Some(track) = next_track {
            self.backend.prefetch(track).await;
        }
    }

    async fn stop(&self) {
        self.position_ms.store(0, Ordering::SeqCst);
        self.set_status(PlaybackStatus::Stopped).await;
        self.bus.publish(AppEvent::TrackChanged(None));
    }

    /// Mirror a backend event onto the bus and advance the queue on natural ends.
    async fn handle_backend_event(&self, event: PlaybackEvent) {
        match &event {
            PlaybackEvent::Position(position_ms) => {
                self.position_ms.store(*position_ms, Ordering::SeqCst);
            }
            PlaybackEvent::Buffered(_) => {}
            PlaybackEvent::Playing => self.set_status(PlaybackStatus::Playing).await,
            PlaybackEvent::Paused => self.set_status(PlaybackStatus::Paused).await,
            PlaybackEvent::Buffering => self.set_status(PlaybackStatus::Buffering).await,
            PlaybackEvent::Error(message) => {
                self.set_status(PlaybackStatus::Paused).await;
                self.bus.publish(AppEvent::Error(message.clone()));
            }
            PlaybackEvent::TrackEnded => {}
        }

        self.bus.publish(AppEvent::Playback(event.clone()));

        if event == PlaybackEvent::TrackEnded {
            self.advance_after_track_end().await;
        }
    }

    /// Move to the next queued track, honouring [`RepeatMode`].
    async fn advance_after_track_end(&self) {
        if self.shutting_down.load(Ordering::SeqCst) {
            return;
        }

        let (last_played, next) = {
            let mut queue = self.queue.lock().await;
            let last = queue.current().cloned();
            let next = queue.next().cloned();
            (last, next)
        };
        if next.is_none() {
            self.bus.publish(AppEvent::QueueExhausted(last_played));
        }
        if let Err(err) = self.switch_to(next).await {
            warn!(error = %err, "failed to advance to the next queued track");
        }
    }
}

/// Advance the queue for an explicit user skip.
///
/// `RepeatMode::One` is disabled for the step so the user can leave a repeated
/// track, then restored; `RepeatMode::All` still wraps around.
fn skip_forward(queue: &mut QueueManager) -> Option<QueueItem> {
    let repeat = queue.repeat_mode();
    if repeat == RepeatMode::One {
        queue.set_repeat(RepeatMode::Off);
    }

    let item = queue.next().cloned();

    if repeat == RepeatMode::One {
        queue.set_repeat(repeat);
    }
    item
}

async fn run_event_loop(controller: Weak<Inner>, mut events: broadcast::Receiver<PlaybackEvent>) {
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                warn!(skipped, "playback event stream lagged");
                continue;
            }
            Err(broadcast::error::RecvError::Closed) => break,
        };

        let Some(inner) = controller.upgrade() else {
            break;
        };
        inner.handle_backend_event(event).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_playback::TrackRef;

    fn item(id: &str) -> QueueItem {
        QueueItem::new(
            TrackRef::catalog(id, "us"),
            format!("track {id}"),
            "artist",
            "album",
            Some(180_000),
        )
    }

    #[test]
    fn explicit_skip_leaves_repeat_one() {
        let mut queue = QueueManager::new();
        queue.set_tracks(vec![item("1"), item("2")], None);
        queue.set_repeat(RepeatMode::One);

        let next = skip_forward(&mut queue).expect("advanced");

        assert_eq!(next.track.track_id, "2");
        assert_eq!(queue.repeat_mode(), RepeatMode::One);
    }

    #[test]
    fn explicit_skip_wraps_under_repeat_all() {
        let mut queue = QueueManager::new();
        queue.set_tracks(vec![item("1"), item("2")], Some(1));
        queue.set_repeat(RepeatMode::All);

        let next = skip_forward(&mut queue).expect("advanced");

        assert_eq!(next.track.track_id, "1");
    }

    #[test]
    fn explicit_skip_at_the_end_stops_under_repeat_off() {
        let mut queue = QueueManager::new();
        queue.set_tracks(vec![item("1")], None);

        assert!(skip_forward(&mut queue).is_none());
    }
}
