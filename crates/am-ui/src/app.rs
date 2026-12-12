//! Root `gpui` view: state ownership, live runtime wiring, and window boot.

use crate::components::context_menu::{
    ContextMenuState, ContextMenuTarget, CreatePlaylistModal, PlaylistModalField,
    render_context_menu, render_create_playlist_modal,
};
use crate::components::icons::{EmbeddedAssets, Icon, icon};
use crate::components::now_playing::{DockActions, now_playing_dock};
use crate::data::{CardKind, LibrarySnapshot, MediaCard, SearchSnapshot, demo_lyrics, demo_snapshot};
use crate::runtime::{ARTWORK_SIZE, AppRuntime, ArtworkMap, LibrarySyncReport, await_task};
use crate::state::{QueueTab, RightPanel, Route, SessionState, UiState};
use crate::theme::{AlphaExt, M3Theme, M3Tokens};
use crate::views;
use am_api::{Artwork, PlaylistTrackInput, Song};
use am_core::{AppEvent, PlaybackSnapshot, PlaybackStatus, QueueItem, RepeatMode};
use gpui::{
    Animation, AnimationExt, App, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, NavigationDirection, Pixels, Point, QuitMode,
    Render, ScrollHandle, Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div, point,
    prelude::*, px, size,
};
use rand::seq::{IndexedRandom, SliceRandom};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

/// Catalogue results requested per live search.
const SEARCH_LIMIT: u32 = 25;
/// Quiet period before a keystroke triggers a live catalog request.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// A deck-level click handler shared by every dock control.
pub type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A point in the in-window Back/Forward navigation history.
#[derive(Debug, Clone, PartialEq)]
pub enum NavEntry {
    Route(Route),
    Collection(MediaCard),
}

/// State for the Album / Playlist / Artist drill-down view.
#[derive(Debug, Clone)]
pub struct CollectionViewState {
    pub card: MediaCard,
    pub tracks: Vec<Song>,
    pub description: Option<String>,
    pub tagline: Option<String>,
    pub selected: HashSet<usize>,
    pub last_selected: Option<usize>,
    pub loading: bool,
    pub error: Option<String>,
}

/// The Material 3 Expressive application window.
pub struct AppleMusicApp {
    /// Active design tokens; re-seeded from the playing track's artwork palette.
    pub tokens: M3Tokens,
    pub state: UiState,
    pub library: LibrarySnapshot,
    pub results: SearchSnapshot,
    /// Live recently-played / heavy-rotation cards from `am-api`.
    pub feed: Vec<MediaCard>,
    /// Active Album / Playlist / Artist detail view state.
    pub active_collection: Option<CollectionViewState>,
    /// Tokio runtime, playback controller, MPRIS service, caches.
    pub runtime: AppRuntime,
    /// Downloaded artwork keyed by Apple artwork URL.
    pub artwork: ArtworkMap,
    pub dock: DockActions,
    pub storefront: String,
    pub root_focus: FocusHandle,
    pub search_focus: FocusHandle,
    pub token_focus: FocusHandle,
    pub playlist_modal_focus: FocusHandle,
    /// Open right-click / `...` context menu, if any.
    pub context_menu: Option<ContextMenuState>,
    /// Open "Create New Playlist" modal dialog, if any.
    pub create_playlist_modal: Option<CreatePlaylistModal>,
    /// Current window viewport dimensions `(width, height)` in pixels.
    pub viewport_size: (f32, f32),
    /// Last album ID chosen by "Random Album" to avoid back-to-back repeats.
    last_random_album_id: Option<String>,
    /// Guards against overlapping Autoplay fetches.
    autoplay_in_flight: bool,
    /// Track IDs already played during this session so Autoplay doesn't repeat them.
    autoplay_history: HashSet<String>,
    /// Browser-style Back/Forward navigation stacks (wired to top bar & mouse buttons).
    pub nav_back: Vec<NavEntry>,
    pub nav_forward: Vec<NavEntry>,
    /// Monotonic animation keys incremented on transitions to replay GPUI entrance animations.
    pub nav_anim_id: usize,
    pub panel_anim_id: usize,
    pub context_menu_anim_id: usize,
    pub modal_anim_id: usize,
    pub lyric_anim_id: usize,
    /// Scroll handle for the synced lyrics panel so active lines auto-follow playback.
    pub lyrics_scroll: ScrollHandle,
    last_active_lyric: Option<usize>,
    /// Current animated highlight pill `(content_top, height)` in lyrics content space.
    pub lyric_hl_current: Option<(f32, f32)>,
    /// Unified 60fps animation task driving both the highlight pill glide and smooth scroll.
    _lyric_anim_task: Option<Task<()>>,
    /// Saved volume before pressing `m` to mute, so unmuting restores it.
    pre_mute_volume: f32,
    /// Items handed to the controller, so queue rows can jump by index.
    pub queue_items: Vec<QueueItem>,
    /// Index of the active queue item, mirrored from the controller snapshot.
    pub queue_index: Option<usize>,
    /// Current usable width (px) of the main scrollable pane for responsive card grids.
    pub content_width: f32,
    /// Backend event pump; dropping it stops the subscription.
    _events_task: Option<Task<()>>,
    /// Playhead ticker; only runs for the mock backend. Dropping it stops it.
    _tick_task: Option<Task<()>>,
    /// Pending debounced catalog search.
    _search_task: Option<Task<()>>,
    /// Artwork URLs with a download in flight.
    _artwork_in_flight: HashSet<String>,
    /// Whether the snapshot on screen is the bundled demo library, whose artwork
    /// URLs are placeholders and must not be fetched.
    demo_library: bool,
    /// Saved playhead position (ms) to seek to the first time the restored track starts playing.
    pending_resume_position_ms: Option<u64>,
    /// Queue ID of the track restored from `session.json` so its initial `TrackChanged`
    /// event preserves the saved playhead position.
    restored_queue_id: Option<u64>,
}

impl AppleMusicApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let runtime = AppRuntime::boot();
        let session = runtime
            .paths()
            .map(|paths| SessionState::load(&paths.session_file()))
            .unwrap_or_default();
        // Catppuccin Mocha is the launch default unless the user saved Latte.
        let dark = session.dark_mode;
        let authenticated = runtime.is_authenticated();
        let cached = runtime.read_library().filter(|library| !library.is_empty());
        let demo_library = !authenticated && cached.is_none();
        let library = match cached {
            Some(snapshot) => snapshot,
            None if authenticated => LibrarySnapshot::default(),
            None => demo_snapshot(),
        };
        let needs_initial_sync = authenticated && library.albums.is_empty();
        let tokens = M3Tokens::new(M3Theme::from_seed(library.hero_seed(), dark));
        let storefront = runtime.storefront();
        let status = runtime.status();

        let mut ui_state = UiState::new();
        ui_state.set_volume(session.volume);
        ui_state.shuffle = session.shuffle;
        ui_state.repeat = session.repeat;
        ui_state.autoplay = session.autoplay;
        ui_state.favorites = session.favorites.into_iter().collect();
        ui_state.library_tab = session.library_tab;
        ui_state.right_panel = session.right_panel;
        ui_state.lyrics_follow = session.lyrics_follow;

        let mut app = Self {
            tokens,
            state: ui_state,
            library,
            results: SearchSnapshot::default(),
            feed: Vec::new(),
            active_collection: None,
            runtime,
            artwork: ArtworkMap::new(),
            dock: DockActions {
                play_pause: Rc::new(|_, _, _| {}),
                next: Rc::new(|_, _, _| {}),
                previous: Rc::new(|_, _, _| {}),
                shuffle: Rc::new(|_, _, _| {}),
                repeat: Rc::new(|_, _, _| {}),
                open_now_playing: Rc::new(|_, _, _| {}),
                toggle_lyrics: Rc::new(|_, _, _| {}),
                toggle_queue: Rc::new(|_, _, _| {}),
                toggle_favorite: Rc::new(|_, _, _| {}),
                toggle_autoplay: Rc::new(|_, _, _| {}),
                seek_preview: Rc::new(|_, _, _| {}),
                seek: Rc::new(|_, _, _| {}),
                volume_start: Rc::new(|_, _, _| {}),
                volume: Rc::new(|_, _, _| {}),
                volume_end: Rc::new(|_, _| {}),
            },
            storefront,
            root_focus: cx.focus_handle(),
            search_focus: cx.focus_handle(),
            token_focus: cx.focus_handle(),
            playlist_modal_focus: cx.focus_handle(),
            context_menu: None,
            create_playlist_modal: None,
            viewport_size: (1280.0, 820.0),
            last_random_album_id: None,
            autoplay_in_flight: false,
            autoplay_history: HashSet::new(),
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            nav_anim_id: 0,
            panel_anim_id: 0,
            context_menu_anim_id: 0,
            modal_anim_id: 0,
            lyric_anim_id: 0,
            lyrics_scroll: ScrollHandle::new(),
            last_active_lyric: None,
            lyric_hl_current: None,
            _lyric_anim_task: None,
            pre_mute_volume: if session.volume > 0.01 {
                session.volume
            } else {
                0.8
            },
            queue_items: Vec::new(),
            queue_index: None,
            content_width: 1200.0,
            _events_task: None,
            _tick_task: None,
            _search_task: None,
            _artwork_in_flight: HashSet::new(),
            demo_library,
            pending_resume_position_ms: None,
            restored_queue_id: None,
        };

        // A clean CDM boot needs no toast: the Settings screen already reports the
        // backend, and a strip on every launch is noise. Only a silent mock
        // fallback is worth telling the user about.
        if status.is_fallback() {
            app.state.status_message = Some(format!("{} — {}", status.headline(), status.detail()));
        }

        // Seed the controller with the saved volume, shuffle, and repeat mode.
        drop(app.runtime.set_volume(app.state.volume));
        if app.state.shuffle {
            drop(app.runtime.set_shuffle(true));
        }
        if app.state.repeat != am_core::RepeatMode::Off {
            drop(app.runtime.set_repeat(app.state.repeat));
        }

        let dock = app.build_dock_actions(cx);
        app.dock = dock;
        app.start_event_pump(cx);
        if app.runtime.status().is_fallback() {
            app.start_ticker(cx);
        }

        // Restore the last song and queue without auto-playing audio on boot.
        if !session.queue_items.is_empty() {
            let idx = session
                .queue_index
                .unwrap_or(0)
                .min(session.queue_items.len() - 1);
            let restored = session.queue_items[idx].clone();
            let seed = app.seed_for_track(&restored);
            app.queue_items = session.queue_items.clone();
            app.queue_index = Some(idx);
            app.state.set_now_playing(restored.clone(), seed);
            app.state.set_position_ms(session.position_ms);
            app.tokens = app.tokens.with_seed(seed);
            app.pending_resume_position_ms = (session.position_ms > 1_000).then_some(session.position_ms);
            app.restored_queue_id = Some(restored.queue_id);
            if let Some(url) = restored.artwork_url.clone() {
                app.ensure_artwork(url, cx);
            }
            app.load_lyrics(&restored, cx);
            drop(app.runtime.set_queue(session.queue_items, Some(idx)));
        }

        app.prime_artwork(cx);
        app.refresh_feed(cx);
        if needs_initial_sync {
            app.sync_library(cx);
        }
        window.focus(&app.root_focus, cx);
        app
    }

    /// Persist the current playback and UI session to `session.json`.
    pub fn save_session(&self) {
        let Some(paths) = self.runtime.paths() else {
            return;
        };
        let session = SessionState {
            volume: self.state.volume,
            shuffle: self.state.shuffle,
            repeat: self.state.repeat,
            autoplay: self.state.autoplay,
            favorites: self.state.favorites.iter().cloned().collect(),
            dark_mode: self.tokens.is_dark(),
            library_tab: self.state.library_tab,
            right_panel: self.state.right_panel,
            lyrics_follow: self.state.lyrics_follow,
            queue_items: self.queue_items.clone(),
            queue_index: self.queue_index,
            position_ms: self.state.position_ms,
        };
        if let Err(err) = session.save(&paths.session_file()) {
            tracing::debug!(%err, "failed to persist session state");
        }
    }

    fn build_dock_actions(&self, cx: &mut Context<Self>) -> DockActions {
        DockActions {
            play_pause: Rc::new(
                cx.listener(|app, _event: &ClickEvent, _window, cx| app.toggle_play_pause(cx)),
            ),
            next: Rc::new(cx.listener(|app, _event: &ClickEvent, _window, cx| app.skip_next(cx))),
            previous: Rc::new(
                cx.listener(|app, _event: &ClickEvent, _window, cx| app.skip_previous(cx)),
            ),
            shuffle: Rc::new(
                cx.listener(|app, _event: &ClickEvent, _window, cx| app.toggle_shuffle(cx)),
            ),
            repeat: Rc::new(
                cx.listener(|app, _event: &ClickEvent, _window, cx| app.cycle_repeat(cx)),
            ),
            open_now_playing: Rc::new(cx.listener(|app, _event: &ClickEvent, _window, cx| {
                app.toggle_dock_route(Route::NowPlaying, cx);
            })),
            toggle_lyrics: Rc::new(cx.listener(|app, _event: &ClickEvent, _window, cx| {
                app.toggle_right_panel(RightPanel::Lyrics, cx);
            })),
            toggle_queue: Rc::new(cx.listener(|app, _event: &ClickEvent, _window, cx| {
                app.toggle_right_panel(RightPanel::Queue, cx);
            })),
            toggle_favorite: Rc::new(cx.listener(|app, _event: &ClickEvent, _window, cx| {
                app.toggle_current_favorite(cx);
            })),
            toggle_autoplay: Rc::new(cx.listener(|app, _event: &ClickEvent, _window, cx| {
                app.toggle_autoplay(cx);
            })),
            seek_preview: Rc::new(cx.processor(|app, fraction: f32, _window, cx| {
                app.preview_seek(fraction, cx);
            })),
            seek: Rc::new(
                cx.processor(|app, fraction: f32, _window, cx| app.commit_seek(fraction, cx)),
            ),
            volume_start: Rc::new(cx.processor(|app, volume: f32, _window, cx| {
                app.state.dragging_volume = true;
                app.set_volume(volume, cx);
            })),
            volume: Rc::new(
                cx.processor(|app, volume: f32, _window, cx| app.set_volume(volume, cx)),
            ),
            volume_end: {
                let end = cx.processor(|app, _: (), _window, cx| {
                    app.state.dragging_volume = false;
                    app.save_session();
                    cx.notify();
                });
                Rc::new(move |window, cx| end((), window, cx))
            },
        }
    }

    // ---- runtime pumps ---------------------------------------------------

    fn start_event_pump(&mut self, cx: &mut Context<Self>) {
        let mut receiver = self.runtime.events().subscribe();
        self._events_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                match receiver.recv().await {
                    Ok(event) => {
                        if weak
                            .update(cx, |app, cx| app.handle_event(event, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!(skipped, "UI event pump lagged; resyncing snapshot");
                        if weak
                            .update(cx, |app, cx| app.refresh_snapshot(cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }));
    }

    /// Keep the playhead moving for the mock backend; real CDM playback reports
    /// its own `PlaybackEvent::Position(ms)` from the decoder.
    fn start_ticker(&mut self, cx: &mut Context<Self>) {
        let step = self.tokens.motion.position_tick_ms;
        let interval = Duration::from_millis(step);
        self._tick_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let alive = weak
                    .update(cx, |app, cx| {
                        if app.state.tick(step) {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    fn stop_ticker(&mut self) {
        self._tick_task = None;
    }

    fn handle_event(&mut self, event: AppEvent, cx: &mut Context<Self>) {
        match event {
            AppEvent::Playback(playback) => {
                use am_playback::PlaybackEvent as Backend;
                match playback {
                    Backend::Playing => {
                        self.state.set_status(PlaybackStatus::Playing);
                        if let Some(pos) = self.pending_resume_position_ms.take() {
                            self.state.set_position_ms(pos);
                            drop(self.runtime.seek(pos));
                        }
                    }
                    Backend::Paused => {
                        self.state.set_status(PlaybackStatus::Paused);
                        self.save_session();
                    }
                    Backend::Buffering => self.state.set_status(PlaybackStatus::Buffering),
                    Backend::Position(ms) => self.state.set_position_ms(ms),
                    Backend::Buffered(ms) => self.state.set_buffered_ms(ms),
                    // The controller advances the queue itself; the follow-up
                    // `TrackChanged` event repaints the deck.
                    Backend::TrackEnded => {}
                    Backend::Error(message) => {
                        self.state.status_message = Some(message);
                        self.state.set_status(PlaybackStatus::Paused);
                    }
                }
            }
            AppEvent::TrackChanged(item) => match item {
                Some(item) => self.apply_track(item, cx),
                None => {
                    self.state.now_playing = None;
                    self.state.set_status(PlaybackStatus::Stopped);
                    self.state.set_up_next(Vec::new());
                    self.queue_index = None;
                }
            },
            AppEvent::VolumeChanged(volume) => self.state.set_volume(volume),
            AppEvent::ShuffleChanged(enabled) => self.state.shuffle = enabled,
            AppEvent::RepeatModeChanged(mode) => self.state.repeat = mode,
            AppEvent::LibrarySynced => self.reload_from_cache(cx),
            AppEvent::QueueChanged => self.refresh_snapshot(cx),
            AppEvent::QueueExhausted(last_item) => {
                if self.state.autoplay && self.state.repeat == RepeatMode::Off {
                    self.trigger_autoplay(last_item, cx);
                }
            }
            AppEvent::Error(message) => self.state.status_message = Some(message),
        }
        cx.notify();
    }

    /// Palette, lyrics, artwork, and queue refresh for a newly active track.
    fn apply_track(&mut self, item: QueueItem, cx: &mut Context<Self>) {
        self.autoplay_history.insert(item.track.track_id.clone());
        self.last_active_lyric = None;
        self.lyric_hl_current = None;
        self._lyric_anim_task = None;
        let seed = self.seed_for_track(&item);
        let is_restored = self.restored_queue_id.take() == Some(item.queue_id)
            && self.state.status == PlaybackStatus::Stopped;
        let preserved_pos = if is_restored {
            self.state.position_ms
        } else {
            self.pending_resume_position_ms = None;
            0
        };
        self.state.set_now_playing(item.clone(), seed);
        if preserved_pos > 0 {
            self.state.set_position_ms(preserved_pos);
        }
        self.tokens = self.tokens.with_seed(seed);

        if let Some(url) = item.artwork_url.clone() {
            self.ensure_artwork(url, cx);
        }
        self.load_lyrics(&item, cx);
        self.refresh_snapshot(cx);
        if !is_restored {
            self.save_session();
        }
    }

    fn seed_for_track(&self, item: &QueueItem) -> crate::theme::Rgb8 {
        self.library
            .songs
            .iter()
            .find(|song| song.id == item.track.track_id || song.attributes.name == item.title)
            .and_then(|song| song.attributes.artwork.as_ref())
            .map(M3Theme::seed_from_artwork)
            .or_else(|| {
                self.library
                    .albums
                    .iter()
                    .find(|album| album.attributes.name == item.album)
                    .and_then(|album| album.attributes.artwork.as_ref())
                    .map(M3Theme::seed_from_artwork)
            })
            .unwrap_or(self.tokens.theme.seed)
    }

    fn refresh_snapshot(&mut self, cx: &mut Context<Self>) {
        let receiver = self.runtime.snapshot();
        cx.spawn(async move |weak, cx| {
            let Ok(snapshot) = await_task(receiver).await else {
                return;
            };
            let _ = weak.update(cx, |app, cx| {
                app.apply_snapshot(snapshot);
                cx.notify();
            });
        })
        .detach();
    }

    /// Mirror controller state (queue, repeat, shuffle, position).
    ///
    /// Volume is deliberately not taken from the snapshot: `AppEvent::VolumeChanged`
    /// is authoritative, and a snapshot racing a slider drag would flicker it.
    fn apply_snapshot(&mut self, snapshot: PlaybackSnapshot) {
        let index_changed = self.queue_index != snapshot.current_index;
        self.queue_index = snapshot.current_index;
        self.state.set_status(snapshot.status);
        self.state.set_up_next(snapshot.up_next);
        self.state.queue_history = snapshot.history;
        self.state.shuffle = snapshot.shuffle;
        self.state.repeat = snapshot.repeat;
        if snapshot.position_ms > 0 {
            self.state.set_position_ms(snapshot.position_ms);
        }
        if index_changed {
            self.save_session();
        }
    }

    // ---- transport -------------------------------------------------------

    pub fn toggle_play_pause(&mut self, cx: &mut Context<Self>) {
        // No controller queue yet (first run, or the backend was just rebuilt):
        // reseed it instead of toggling a transport with nothing loaded.
        if self.state.now_playing.is_none() || self.queue_index.is_none() {
            let items = if self.queue_items.is_empty() {
                let storefront = self.storefront.clone();
                self.library
                    .songs
                    .iter()
                    .map(|song| QueueItem::from_song(song, storefront.clone()))
                    .collect()
            } else {
                self.queue_items.clone()
            };
            if items.is_empty() {
                self.state.status_message =
                    Some("Nothing to play yet — sync your library or search the catalog.".into());
                cx.notify();
                return;
            }
            self.start_items(items, 0, cx);
            return;
        }

        let receiver = self.runtime.toggle_play_pause();
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message = Some(err);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn skip_next(&mut self, cx: &mut Context<Self>) {
        if self.state.up_next.is_empty()
            && self.state.autoplay
            && self.state.repeat == RepeatMode::Off
        {
            let seed = self.state.now_playing.as_ref().map(|n| n.item.clone());
            self.trigger_autoplay(seed, cx);
            return;
        }
        let receiver = self.runtime.next();
        self.finish_skip(receiver, cx);
    }

    pub fn skip_previous(&mut self, cx: &mut Context<Self>) {
        let receiver = self.runtime.previous();
        self.finish_skip(receiver, cx);
    }

    fn finish_skip(
        &mut self,
        receiver: tokio::sync::oneshot::Receiver<Result<Option<QueueItem>, String>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |weak, cx| {
            match await_task(receiver).await {
                // `None` means the queue ran out and playback stopped; the
                // controller already published `TrackChanged(None)`.
                Ok(Some(_)) | Ok(None) => {}
                Err(err) => {
                    let _ = weak.update(cx, |app, cx| {
                        app.state.status_message = Some(err);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn preview_seek(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.state.dragging_seek = Some(fraction.clamp(0.0, 1.0));
        cx.notify();
    }

    pub fn commit_seek(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.state.dragging_seek = None;
        self.seek_to(fraction, cx);
    }

    pub fn seek_to(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.pending_resume_position_ms = None;
        let position = self.state.seek_to_fraction(fraction);
        self.save_session();
        let receiver = self.runtime.seek(position);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message = Some(err);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Seek relative to the current playhead by `delta_ms` (clamped to track duration).
    pub fn seek_by_ms(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        let duration = self.state.duration_ms();
        if duration == 0 {
            return;
        }
        let target = (self.state.position_ms as i64 + delta_ms).clamp(0, duration as i64) as u64;
        let fraction = target as f32 / duration as f32;
        self.seek_to(fraction, cx);
    }

    /// Mute or restore the previous non-zero volume.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.state.volume > 0.01 {
            self.pre_mute_volume = self.state.volume;
            self.set_volume(0.0, cx);
        } else {
            let restore = if self.pre_mute_volume > 0.01 {
                self.pre_mute_volume
            } else {
                0.8
            };
            self.set_volume(restore, cx);
        }
    }

    /// Window-wide keyboard shortcuts (ignored while a text field holds focus).
    pub fn handle_global_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctrl = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let shift = event.keystroke.modifiers.shift;
        let key = event.keystroke.key.as_str();

        // Ctrl+K / Ctrl+F always focus the search bar from anywhere.
        if ctrl && matches!(key, "k" | "f") {
            self.focus_search(window, cx);
            return;
        }

        // Never hijack typing while the search bar, Settings token box, or playlist modal is focused.
        if self.search_focus.is_focused(window)
            || self.token_focus.is_focused(window)
            || self.playlist_modal_focus.is_focused(window)
            || self.create_playlist_modal.is_some()
        {
            return;
        }

        if ctrl {
            match key {
                "1" => self.go_top_route(Route::Home, cx),
                "2" => self.go_top_route(Route::Library, cx),
                "," => self.toggle_dock_route(Route::Settings, cx),
                "r" => {
                    if self.state.route == Route::Home {
                        self.refresh_feed(cx);
                    } else {
                        self.sync_library(cx);
                    }
                }
                _ => {}
            }
            return;
        }

        match key {
            "space" => self.toggle_play_pause(cx),
            "right" if shift => self.skip_next(cx),
            "left" if shift => self.skip_previous(cx),
            "right" => self.seek_by_ms(5_000, cx),
            "left" => self.seek_by_ms(-5_000, cx),
            "n" => self.skip_next(cx),
            "p" => self.skip_previous(cx),
            "up" | "=" | "+" => self.set_volume((self.state.volume + 0.05).min(1.0), cx),
            "down" | "-" => self.set_volume((self.state.volume - 0.05).max(0.0), cx),
            "m" => self.toggle_mute(cx),
            "s" => self.toggle_shuffle(cx),
            "r" => self.cycle_repeat(cx),
            "l" => self.toggle_right_panel(RightPanel::Lyrics, cx),
            "q" => self.toggle_right_panel(RightPanel::Queue, cx),
            "/" => self.focus_search(window, cx),
            "1" => self.go_top_route(Route::Home, cx),
            "2" => self.go_top_route(Route::Library, cx),
            "escape" => {
                if self.context_menu.is_some() {
                    self.close_context_menu(cx);
                } else if self.create_playlist_modal.is_some() {
                    self.close_create_playlist_modal(cx);
                } else if self
                    .active_collection
                    .as_ref()
                    .is_some_and(|c| !c.selected.is_empty())
                {
                    self.clear_collection_selection(cx);
                } else if self.state.right_panel != RightPanel::None {
                    self.close_right_panel(cx);
                } else if self.state.route == Route::Collection {
                    self.close_collection(cx);
                } else if matches!(self.state.route, Route::NowPlaying | Route::Settings) {
                    let back = self.state.previous_route;
                    self.go_top_route(back, cx);
                }
            }
            _ => {}
        }
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.state.set_volume(volume);
        let volume = self.state.volume;
        if !self.state.dragging_volume {
            self.save_session();
        }
        let receiver = self.runtime.set_volume(volume);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message = Some(err);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.shuffle;
        self.state.shuffle = enabled;
        self.save_session();
        let receiver = self.runtime.set_shuffle(enabled);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message = Some(err);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        let mode = self.state.repeat.cycle();
        self.state.repeat = mode;
        self.save_session();
        let receiver = self.runtime.set_repeat(mode);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message = Some(err);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    // ---- queueing --------------------------------------------------------

    /// Replace the queue with `songs`, jump to `index`, and start playback.
    pub fn start_queue(&mut self, songs: &[Song], index: usize, cx: &mut Context<Self>) {
        let storefront = self.storefront.clone();
        let items: Vec<QueueItem> = songs
            .iter()
            .map(|song| QueueItem::from_song(song, storefront.clone()))
            .collect();
        self.start_items(items, index, cx);
    }

    fn start_items(&mut self, items: Vec<QueueItem>, index: usize, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let start = index.min(items.len() - 1);
        self.pending_resume_position_ms = None;
        self.restored_queue_id = None;
        self.queue_items = items.clone();
        self.queue_index = Some(start);
        self.state.set_status(PlaybackStatus::Playing);
        self.save_session();

        let receiver = self.runtime.play_queue(items, start);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message = Some(err);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Open the Album / Playlist / Artist detail view and fetch its real tracks.
    pub fn open_collection(&mut self, card: MediaCard, cx: &mut Context<Self>) {
        self.push_nav_history();
        self.open_collection_inner(card, cx);
    }

    fn open_collection_inner(&mut self, card: MediaCard, cx: &mut Context<Self>) {
        if self.state.route != Route::Collection {
            self.state.previous_route = self.state.route;
        }
        self.state.navigate(Route::Collection);
        self.nav_anim_id = self.nav_anim_id.wrapping_add(1);
        if let Some(url) = card.artwork.clone() {
            self.ensure_artwork(url, cx);
        }

        let (cached_desc, cached_tagline) = self.cached_collection_details(&card);

        if !self.runtime.is_authenticated() {
            let tracks: Vec<Song> = self
                .library
                .songs
                .iter()
                .filter(|song| {
                    song.attributes.album_name == card.title
                        || song.attributes.artist_name == card.title
                })
                .cloned()
                .collect();
            self.active_collection = Some(CollectionViewState {
                card,
                tracks,
                description: cached_desc,
                tagline: cached_tagline,
                selected: HashSet::new(),
                last_selected: None,
                loading: false,
                error: None,
            });
            self.prime_artwork(cx);
            cx.notify();
            return;
        }

        let card_id = card.id.clone();
        self.active_collection = Some(CollectionViewState {
            card: card.clone(),
            tracks: Vec::new(),
            description: cached_desc,
            tagline: cached_tagline,
            selected: HashSet::new(),
            last_selected: None,
            loading: true,
            error: None,
        });

        let details_rx = self.runtime.collection_details(card.clone());
        let details_card_id = card_id.clone();
        cx.spawn(async move |weak, cx| {
            if let Ok((desc, tagline)) = await_task(details_rx).await {
                let _ = weak.update(cx, |app, cx| {
                    let Some(active) = app.active_collection.as_mut() else {
                        return;
                    };
                    if active.card.id != details_card_id {
                        return;
                    }
                    if desc.is_some() {
                        active.description = desc;
                    }
                    if tagline.is_some() {
                        active.tagline = tagline;
                    }
                    cx.notify();
                });
            }
        })
        .detach();

        let receiver = self.runtime.collection_tracks(card);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                let Some(active) = app.active_collection.as_mut() else {
                    return;
                };
                if active.card.id != card_id {
                    return;
                }
                active.loading = false;
                match result {
                    Ok(tracks) => {
                        active.tracks = tracks;
                        active.error = None;
                        app.prime_artwork(cx);
                    }
                    Err(err) => {
                        active.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Return from the Album / Playlist / Artist detail view to the previous screen.
    pub fn close_collection(&mut self, cx: &mut Context<Self>) {
        if !self.nav_back.is_empty() {
            self.navigate_back(cx);
            return;
        }
        let back = self.state.previous_route;
        self.state.navigate(back);
        self.nav_anim_id = self.nav_anim_id.wrapping_add(1);
        cx.notify();
    }

    fn current_nav_entry(&self) -> NavEntry {
        if self.state.route == Route::Collection
            && let Some(active) = self.active_collection.as_ref()
        {
            NavEntry::Collection(active.card.clone())
        } else {
            NavEntry::Route(self.state.route)
        }
    }

    fn push_nav_history(&mut self) {
        let cur = self.current_nav_entry();
        if self.nav_back.last() != Some(&cur) {
            self.nav_back.push(cur);
            if self.nav_back.len() > 50 {
                self.nav_back.remove(0);
            }
        }
        self.nav_forward.clear();
    }

    pub fn navigate_back(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.nav_back.pop() else {
            return;
        };
        let cur = self.current_nav_entry();
        self.nav_forward.push(cur);
        self.apply_nav_entry(target, cx);
    }

    pub fn navigate_forward(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.nav_forward.pop() else {
            return;
        };
        let cur = self.current_nav_entry();
        self.nav_back.push(cur);
        self.apply_nav_entry(target, cx);
    }

    fn apply_nav_entry(&mut self, entry: NavEntry, cx: &mut Context<Self>) {
        match entry {
            NavEntry::Route(route) => {
                self.state.navigate(route);
                self.nav_anim_id = self.nav_anim_id.wrapping_add(1);
                self.prime_artwork(cx);
                cx.notify();
            }
            NavEntry::Collection(card) => {
                self.open_collection_inner(card, cx);
            }
        }
    }

    /// Play the currently opened Album / Playlist / Artist starting at `index`.
    pub fn play_active_collection(&mut self, index: usize, shuffle: bool, cx: &mut Context<Self>) {
        let Some(tracks) = self
            .active_collection
            .as_ref()
            .map(|c| c.tracks.clone())
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        if self.state.shuffle != shuffle {
            self.state.shuffle = shuffle;
            drop(self.runtime.set_shuffle(shuffle));
        }
        self.start_queue(&tracks, index, cx);
    }

    /// Immediately fetch and play a collection from track 0 (used by the card hover Play FAB).
    pub fn quick_play_collection(&mut self, card: MediaCard, cx: &mut Context<Self>) {
        if !self.runtime.is_authenticated() {
            let tracks: Vec<Song> = self
                .library
                .songs
                .iter()
                .filter(|song| {
                    song.attributes.album_name == card.title
                        || song.attributes.artist_name == card.title
                })
                .cloned()
                .collect();
            if !tracks.is_empty() {
                self.start_queue(&tracks, 0, cx);
            } else {
                self.state.status_message =
                    Some(format!("No cached tracks for \"{}\".", card.title));
                cx.notify();
            }
            return;
        }

        let title = card.title.clone();
        let receiver = self.runtime.collection_tracks(card);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match result {
                Ok(tracks) if !tracks.is_empty() => {
                    app.start_queue(&tracks, 0, cx);
                }
                Ok(_) => {
                    app.state.status_message =
                        Some(format!("No playable tracks found for \"{title}\"."));
                    cx.notify();
                }
                Err(err) => {
                    app.state.status_message = Some(format!("Failed to load \"{title}\": {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Open a collection card in the Album / Playlist / Artist detail view.
    pub fn play_collection(&mut self, card: &MediaCard, cx: &mut Context<Self>) {
        self.open_collection(card.clone(), cx);
    }

    /// Look up any already-cached description and genre/year tagline for `card`.
    fn cached_collection_details(&self, card: &MediaCard) -> (Option<String>, Option<String>) {
        match card.kind {
            CardKind::Album => {
                let album = self
                    .library
                    .albums
                    .iter()
                    .chain(self.results.albums.iter())
                    .find(|a| a.id == card.id);
                let Some(album) = album else {
                    return (None, None);
                };
                let desc = album
                    .attributes
                    .editorial_notes
                    .as_ref()
                    .and_then(|n| n.short.as_deref().or(n.standard.as_deref()))
                    .map(crate::runtime::clean_editorial_text)
                    .filter(|s| !s.is_empty());
                let mut parts = Vec::new();
                if let Some(genre) = album
                    .attributes
                    .genre_names
                    .iter()
                    .find(|g| !g.eq_ignore_ascii_case("music"))
                    .or_else(|| album.attributes.genre_names.first())
                {
                    parts.push(genre.to_uppercase());
                }
                if let Some(date) = album.attributes.release_date.as_deref()
                    && let Some(year) = date.get(..4)
                {
                    parts.push(year.to_string());
                }
                let tagline = (!parts.is_empty()).then(|| parts.join(" \u{00b7} "));
                (desc, tagline)
            }
            CardKind::Playlist => {
                let pl = self
                    .library
                    .playlists
                    .iter()
                    .chain(self.results.playlists.iter())
                    .find(|p| p.id == card.id);
                let desc = pl
                    .and_then(|p| p.attributes.description.as_ref())
                    .and_then(|n| n.short.as_deref().or(n.standard.as_deref()))
                    .map(crate::runtime::clean_editorial_text)
                    .filter(|s| !s.is_empty());
                (desc, None)
            }
            CardKind::Artist => (None, None),
        }
    }

    /// Single-click selection inside the active album/playlist view (supports Ctrl & Shift).
    pub fn select_collection_track(
        &mut self,
        index: usize,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_collection.as_mut() else {
            return;
        };
        if index >= active.tracks.len() {
            return;
        }
        if shift && let Some(anchor) = active.last_selected {
            let (lo, hi) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            if !ctrl {
                active.selected.clear();
            }
            for i in lo..=hi {
                active.selected.insert(i);
            }
        } else if ctrl {
            if !active.selected.remove(&index) {
                active.selected.insert(index);
            }
            active.last_selected = Some(index);
        } else if active.selected.len() == 1 && active.selected.contains(&index) {
            active.selected.clear();
            active.last_selected = None;
        } else {
            active.selected.clear();
            active.selected.insert(index);
            active.last_selected = Some(index);
        }
        cx.notify();
    }

    pub fn clear_collection_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = self.active_collection.as_mut()
            && !active.selected.is_empty()
        {
            active.selected.clear();
            active.last_selected = None;
            cx.notify();
        }
    }

    fn selected_collection_songs(&self) -> Vec<Song> {
        let Some(active) = self.active_collection.as_ref() else {
            return Vec::new();
        };
        let mut indices: Vec<usize> = active.selected.iter().copied().collect();
        indices.sort_unstable();
        indices
            .into_iter()
            .filter_map(|i| active.tracks.get(i).cloned())
            .collect()
    }

    /// Bulk-enqueue all selected tracks in the active collection (Play Next or Add to Queue).
    pub fn enqueue_selected_collection_tracks(&mut self, play_next: bool, cx: &mut Context<Self>) {
        let songs = self.selected_collection_songs();
        if songs.is_empty() {
            return;
        }
        let count = songs.len();
        let storefront = self.storefront.clone();
        let items: Vec<QueueItem> = songs
            .iter()
            .map(|s| QueueItem::from_song(s, &storefront))
            .collect();
        for item in &items {
            if let Some(url) = item.artwork_url.clone() {
                self.ensure_artwork(url, cx);
            }
        }
        let op = if play_next {
            self.runtime.enqueue_many_next(items)
        } else {
            self.runtime.enqueue_many_back(items)
        };
        let msg = if play_next {
            format!("Playing {count} selected track{} next", if count == 1 { "" } else { "s" })
        } else {
            format!("Added {count} selected track{} to queue", if count == 1 { "" } else { "s" })
        };
        self.clear_collection_selection(cx);
        cx.spawn(async move |weak, cx| {
            let res = await_task(op).await;
            let _ = weak.update(cx, |app, cx| match res {
                Ok(()) => {
                    app.state.status_message = Some(msg);
                    app.refresh_snapshot(cx);
                }
                Err(err) => {
                    app.state.status_message = Some(format!("Queue error: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Bulk-favorite all selected tracks in the active collection.
    pub fn favorite_selected_collection_tracks(&mut self, cx: &mut Context<Self>) {
        let songs = self.selected_collection_songs();
        if songs.is_empty() {
            return;
        }
        let count = songs.len();
        for song in &songs {
            let key = song.playable_id().to_string();
            self.state.favorites.insert(key);
            drop(
                self.runtime
                    .set_song_favorite(song.id.clone(), song.is_library(), true),
            );
        }
        self.save_session();
        self.clear_collection_selection(cx);
        self.state.status_message = Some(format!(
            "Favorited {count} track{}",
            if count == 1 { "" } else { "s" }
        ));
        cx.notify();
    }

    /// Open the Create Playlist modal pre-seeded with the currently selected collection tracks.
    pub fn create_playlist_from_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let songs = self.selected_collection_songs();
        if songs.is_empty() {
            return;
        }
        let count = songs.len();
        let inputs: Vec<PlaylistTrackInput> = songs
            .iter()
            .map(|s| {
                if s.is_library() {
                    PlaylistTrackInput::library_song(s.id.clone())
                } else {
                    PlaylistTrackInput::catalog_song(s.playable_id().to_string())
                }
            })
            .collect();
        let label = format!("Includes {count} selected track{}", if count == 1 { "" } else { "s" });
        self.clear_collection_selection(cx);
        self.open_create_playlist_modal(inputs, Some(label), window, cx);
    }

    // ---- context menus, queue management, favorites, playlists, autoplay ----

    pub fn open_context_menu(
        &mut self,
        target: ContextMenuTarget,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu_anim_id = self.context_menu_anim_id.wrapping_add(1);
        self.context_menu = Some(ContextMenuState {
            position,
            target,
            picking_playlist: false,
        });
        cx.notify();
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub fn open_context_playlist_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.context_menu.as_mut() {
            menu.picking_playlist = true;
            cx.notify();
        }
    }

    pub fn enqueue_song_next(&mut self, song: &Song, cx: &mut Context<Self>) {
        let item = QueueItem::from_song(song, &self.storefront);
        let title = item.title.clone();
        if let Some(url) = item.artwork_url.clone() {
            self.ensure_artwork(url, cx);
        }
        let receiver = self.runtime.enqueue_next(item);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match result {
                Ok(_) => {
                    app.state.status_message = Some(format!("Playing \"{title}\" next"));
                    app.refresh_snapshot(cx);
                }
                Err(err) => {
                    app.state.status_message = Some(format!("Queue error: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn enqueue_song_back(&mut self, song: &Song, cx: &mut Context<Self>) {
        let item = QueueItem::from_song(song, &self.storefront);
        let title = item.title.clone();
        if let Some(url) = item.artwork_url.clone() {
            self.ensure_artwork(url, cx);
        }
        let receiver = self.runtime.enqueue_back(item);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match result {
                Ok(_) => {
                    app.state.status_message = Some(format!("Added \"{title}\" to queue"));
                    app.refresh_snapshot(cx);
                }
                Err(err) => {
                    app.state.status_message = Some(format!("Queue error: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Fetch a collection's tracks and either insert them next (`play_next = true`) or append to queue.
    pub fn enqueue_collection(&mut self, card: MediaCard, play_next: bool, cx: &mut Context<Self>) {
        let title = card.title.clone();
        let storefront = self.storefront.clone();
        let receiver = self.runtime.collection_tracks(card);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match result {
                Ok(tracks) if !tracks.is_empty() => {
                    let count = tracks.len();
                    let items: Vec<QueueItem> = tracks
                        .iter()
                        .map(|s| QueueItem::from_song(s, &storefront))
                        .collect();
                    for item in &items {
                        if let Some(url) = item.artwork_url.clone() {
                            app.ensure_artwork(url, cx);
                        }
                    }
                    let op = if play_next {
                        app.runtime.enqueue_many_next(items)
                    } else {
                        app.runtime.enqueue_many_back(items)
                    };
                    let verb = if play_next {
                        format!("Playing \"{title}\" ({count} tracks) next")
                    } else {
                        format!("Added \"{title}\" ({count} tracks) to queue")
                    };
                    cx.spawn(async move |weak, cx| {
                        let res = await_task(op).await;
                        let _ = weak.update(cx, |app, cx| match res {
                            Ok(()) => {
                                app.state.status_message = Some(verb);
                                app.refresh_snapshot(cx);
                            }
                            Err(err) => {
                                app.state.status_message = Some(format!("Queue error: {err}"));
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                Ok(_) => {
                    app.state.status_message = Some(format!("No tracks found for \"{title}\"."));
                    cx.notify();
                }
                Err(err) => {
                    app.state.status_message = Some(format!("Failed to load \"{title}\": {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Fetch a collection's tracks, shuffle them, and start playback immediately.
    pub fn shuffle_play_collection(&mut self, card: MediaCard, cx: &mut Context<Self>) {
        let title = card.title.clone();
        let receiver = self.runtime.collection_tracks(card);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match result {
                Ok(mut tracks) if !tracks.is_empty() => {
                    tracks.shuffle(&mut rand::rng());
                    app.start_queue(&tracks, 0, cx);
                }
                Ok(_) => {
                    app.state.status_message = Some(format!("No tracks found for \"{title}\"."));
                    cx.notify();
                }
                Err(err) => {
                    app.state.status_message = Some(format!("Failed to load \"{title}\": {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn remove_from_queue(&mut self, index: usize, cx: &mut Context<Self>) {
        let receiver = self.runtime.remove_from_queue(index);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                if let Ok(Some(removed)) = result {
                    app.state.status_message =
                        Some(format!("Removed \"{}\" from queue", removed.title));
                }
                app.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn move_queue_item(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let receiver = self.runtime.move_queue_item(from, to);
        cx.spawn(async move |weak, cx| {
            let _ = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| app.refresh_snapshot(cx));
        })
        .detach();
    }

    pub fn move_queue_item_to_top(&mut self, index: usize, cx: &mut Context<Self>) {
        let target = self.queue_index.map(|cur| cur + 1).unwrap_or(0);
        if index > target {
            self.move_queue_item(index, target, cx);
        }
    }

    pub fn clear_up_next(&mut self, cx: &mut Context<Self>) {
        let receiver = self.runtime.clear_up_next();
        cx.spawn(async move |weak, cx| {
            let _ = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                app.state.status_message = Some("Cleared Up Next queue".to_string());
                app.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn select_queue_tab(&mut self, tab: QueueTab, cx: &mut Context<Self>) {
        if self.state.queue_tab != tab {
            self.state.queue_tab = tab;
            cx.notify();
        }
    }

    pub fn clear_queue_history(&mut self, cx: &mut Context<Self>) {
        let receiver = self.runtime.clear_history();
        cx.spawn(async move |weak, cx| {
            let _ = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                app.state.status_message = Some("Cleared playback history".to_string());
                app.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    /// Rewind/replay a track from queue history immediately while keeping Up Next intact.
    pub fn play_history_item(&mut self, item: QueueItem, cx: &mut Context<Self>) {
        if let Some(url) = item.artwork_url.clone() {
            self.ensure_artwork(url, cx);
        }
        let receiver = self.runtime.play_now_keeping_up_next(item);
        self.finish_skip(receiver, cx);
    }

    /// History rows in most-recent-first order for the Queue sidebar's History tab.
    pub fn history_rows(&self) -> Vec<(QueueItem, crate::data::TrackRow)> {
        self.state
            .queue_history
            .iter()
            .rev()
            .map(|item| {
                let seed = self.seed_for_track(item);
                let row = crate::data::TrackRow {
                    id: item.track.track_id.clone(),
                    title: item.title.clone(),
                    artist: item.artist.clone(),
                    album: item.album.clone(),
                    duration_ms: item.duration_ms,
                    seed,
                    artwork: item.artwork_url.clone(),
                };
                (item.clone(), row)
            })
            .collect()
    }

    /// Pick a random album from the user's library and start playing it immediately.
    pub fn play_random_album(&mut self, cx: &mut Context<Self>) {
        let albums = self.library.cards(crate::state::LibraryTab::Albums, usize::MAX);
        if albums.is_empty() {
            self.state.status_message =
                Some("No albums in your library yet — sync your library first.".to_string());
            cx.notify();
            return;
        }
        let candidates: Vec<&MediaCard> = if albums.len() > 1 {
            albums
                .iter()
                .filter(|c| self.last_random_album_id.as_deref() != Some(c.id.as_str()))
                .collect()
        } else {
            albums.iter().collect()
        };
        let Some(chosen) = candidates.choose(&mut rand::rng()).copied().cloned() else {
            return;
        };
        self.last_random_album_id = Some(chosen.id.clone());
        self.state.status_message = Some(format!(
            "Playing random album: {} \u{2014} {}",
            chosen.title, chosen.subtitle
        ));
        cx.notify();
        self.quick_play_collection(chosen, cx);
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.state.favorites.contains(id)
    }

    pub fn toggle_current_favorite(&mut self, cx: &mut Context<Self>) {
        let Some(now) = self.state.now_playing.as_ref() else {
            return;
        };
        let item = now.item.clone();
        self.toggle_queue_item_favorite(&item, cx);
    }

    pub fn toggle_song_favorite(&mut self, song: &Song, cx: &mut Context<Self>) {
        let key = song.playable_id().to_string();
        let now_fav = !self.state.favorites.contains(&key);
        if now_fav {
            self.state.favorites.insert(key.clone());
        } else {
            self.state.favorites.remove(&key);
        }
        self.save_session();
        let title = song.attributes.name.clone();
        self.state.status_message = Some(if now_fav {
            format!("Favorited \"{title}\"")
        } else {
            format!("Removed \"{title}\" from favorites")
        });
        cx.notify();

        let api_id = song.id.clone();
        let is_library = song.is_library();
        let receiver = self.runtime.set_song_favorite(api_id, is_library, now_fav);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message =
                        Some(format!("Saved locally; Apple Music rating sync failed: {err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_queue_item_favorite(&mut self, item: &QueueItem, cx: &mut Context<Self>) {
        let key = item.track.track_id.clone();
        let now_fav = !self.state.favorites.contains(&key);
        if now_fav {
            self.state.favorites.insert(key.clone());
        } else {
            self.state.favorites.remove(&key);
        }
        self.save_session();
        let title = item.title.clone();
        self.state.status_message = Some(if now_fav {
            format!("Favorited \"{title}\"")
        } else {
            format!("Removed \"{title}\" from favorites")
        });
        cx.notify();

        let receiver = self
            .runtime
            .set_song_favorite(key, item.track.is_library, now_fav);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message =
                        Some(format!("Saved locally; Apple Music rating sync failed: {err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_album_favorite(&mut self, card: &MediaCard, cx: &mut Context<Self>) {
        let key = card.id.clone();
        let now_fav = !self.state.favorites.contains(&key);
        if now_fav {
            self.state.favorites.insert(key.clone());
        } else {
            self.state.favorites.remove(&key);
        }
        self.save_session();
        let title = card.title.clone();
        self.state.status_message = Some(if now_fav {
            format!("Favorited album \"{title}\"")
        } else {
            format!("Removed album \"{title}\" from favorites")
        });
        cx.notify();

        let receiver = self
            .runtime
            .set_album_favorite(key, card.is_library, now_fav);
        cx.spawn(async move |weak, cx| {
            if let Err(err) = await_task(receiver).await {
                let _ = weak.update(cx, |app, cx| {
                    app.state.status_message =
                        Some(format!("Saved locally; Apple Music rating sync failed: {err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn add_song_to_library(&mut self, song: &Song, cx: &mut Context<Self>) {
        let id = song.playable_id().to_string();
        let title = song.attributes.name.clone();
        let receiver = self.runtime.add_to_library(vec![id], Vec::new(), Vec::new());
        cx.spawn(async move |weak, cx| {
            let res = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match res {
                Ok(()) => {
                    app.state.status_message = Some(format!("Added \"{title}\" to your library"));
                    cx.notify();
                }
                Err(err) => {
                    app.state.status_message =
                        Some(format!("Could not add \"{title}\" to library: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn add_collection_to_library(&mut self, card: &MediaCard, cx: &mut Context<Self>) {
        let title = card.title.clone();
        let (albums, playlists) = match card.kind {
            CardKind::Album => (vec![card.id.clone()], Vec::new()),
            CardKind::Playlist => (Vec::new(), vec![card.id.clone()]),
            CardKind::Artist => return,
        };
        let receiver = self.runtime.add_to_library(Vec::new(), albums, playlists);
        cx.spawn(async move |weak, cx| {
            let res = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match res {
                Ok(()) => {
                    app.state.status_message = Some(format!("Added \"{title}\" to your library"));
                    cx.notify();
                }
                Err(err) => {
                    app.state.status_message =
                        Some(format!("Could not add \"{title}\" to library: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_create_playlist_modal(
        &mut self,
        seed_tracks: Vec<PlaylistTrackInput>,
        seed_label: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal_anim_id = self.modal_anim_id.wrapping_add(1);
        self.create_playlist_modal = Some(CreatePlaylistModal {
            name: String::new(),
            description: String::new(),
            active_field: PlaylistModalField::Name,
            seed_tracks,
            seed_label,
            submitting: false,
        });
        window.focus(&self.playlist_modal_focus, cx);
        cx.notify();
    }

    pub fn close_create_playlist_modal(&mut self, cx: &mut Context<Self>) {
        if self.create_playlist_modal.take().is_some() {
            cx.notify();
        }
    }

    pub fn focus_playlist_modal_field(
        &mut self,
        field: PlaylistModalField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.create_playlist_modal.as_mut() {
            modal.active_field = field;
        }
        window.focus(&self.playlist_modal_focus, cx);
        cx.notify();
    }

    pub fn handle_playlist_modal_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(modal) = self.create_playlist_modal.as_mut() else {
            return;
        };
        let ctrl = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close_create_playlist_modal(cx);
                return;
            }
            "tab" => {
                modal.active_field = match modal.active_field {
                    PlaylistModalField::Name => PlaylistModalField::Description,
                    PlaylistModalField::Description => PlaylistModalField::Name,
                };
            }
            "enter" => {
                self.submit_create_playlist(cx);
                return;
            }
            "backspace" => {
                let buf = match modal.active_field {
                    PlaylistModalField::Name => &mut modal.name,
                    PlaylistModalField::Description => &mut modal.description,
                };
                buf.pop();
            }
            "v" if ctrl => {
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                {
                    let buf = match modal.active_field {
                        PlaylistModalField::Name => &mut modal.name,
                        PlaylistModalField::Description => &mut modal.description,
                    };
                    buf.push_str(text.trim());
                }
            }
            _ => {
                if !ctrl
                    && !event.keystroke.modifiers.alt
                    && let Some(ch) = event.keystroke.key_char.as_deref()
                    && !ch.chars().any(|c| c.is_control())
                {
                    let buf = match modal.active_field {
                        PlaylistModalField::Name => &mut modal.name,
                        PlaylistModalField::Description => &mut modal.description,
                    };
                    buf.push_str(ch);
                }
            }
        }
        cx.notify();
    }

    pub fn submit_create_playlist(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.create_playlist_modal.as_mut() else {
            return;
        };
        if modal.submitting {
            return;
        }
        let name = modal.name.trim().to_string();
        if name.is_empty() {
            self.state.status_message = Some("Enter a playlist name first.".to_string());
            cx.notify();
            return;
        }
        let description = {
            let d = modal.description.trim();
            (!d.is_empty()).then(|| d.to_string())
        };
        let tracks = modal.seed_tracks.clone();
        modal.submitting = true;
        cx.notify();

        let receiver = self.runtime.create_playlist(name.clone(), description, tracks);
        cx.spawn(async move |weak, cx| {
            let res = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match res {
                Ok(playlist) => {
                    let pl_name = playlist.attributes.name.clone();
                    app.library.playlists.insert(0, playlist);
                    app.create_playlist_modal = None;
                    app.state.status_message = Some(format!("Created playlist \"{pl_name}\""));
                    cx.notify();
                }
                Err(err) => {
                    if let Some(m) = app.create_playlist_modal.as_mut() {
                        m.submitting = false;
                    }
                    app.state.status_message =
                        Some(format!("Failed to create playlist \"{name}\": {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn add_tracks_to_playlist(
        &mut self,
        playlist_id: String,
        playlist_name: String,
        tracks: Vec<PlaylistTrackInput>,
        label: String,
        cx: &mut Context<Self>,
    ) {
        let receiver = self.runtime.add_tracks_to_playlist(playlist_id, tracks);
        cx.spawn(async move |weak, cx| {
            let res = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match res {
                Ok(()) => {
                    app.state.status_message =
                        Some(format!("Added {label} to \"{playlist_name}\""));
                    cx.notify();
                }
                Err(err) => {
                    app.state.status_message =
                        Some(format!("Could not add to \"{playlist_name}\": {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_autoplay(&mut self, cx: &mut Context<Self>) {
        self.state.autoplay = !self.state.autoplay;
        self.save_session();
        self.state.status_message = Some(if self.state.autoplay {
            "Autoplay enabled \u{2014} similar tracks will play when the queue ends".to_string()
        } else {
            "Autoplay disabled".to_string()
        });
        cx.notify();
    }

    /// Populate and start similar tracks when Autoplay is active and the queue ends.
    fn trigger_autoplay(&mut self, seed: Option<QueueItem>, cx: &mut Context<Self>) {
        if self.autoplay_in_flight {
            return;
        }
        self.autoplay_in_flight = true;

        let mut exclude: HashSet<String> = self.autoplay_history.clone();
        for item in &self.queue_items {
            exclude.insert(item.track.track_id.clone());
        }
        if let Some(ref s) = seed {
            exclude.insert(s.track.track_id.clone());
        }

        let seed_song_id = seed
            .as_ref()
            .filter(|s| !s.track.is_library)
            .map(|s| s.track.track_id.clone());
        let seed_artist = seed
            .as_ref()
            .map(|s| s.artist.clone())
            .filter(|a| !a.trim().is_empty());

        if self.runtime.is_authenticated()
            && let Some(artist) = seed_artist
        {
            let receiver = self
                .runtime
                .fetch_autoplay_songs(seed_song_id, artist.clone(), 15);
            cx.spawn(async move |weak, cx| {
                let result = await_task(receiver).await;
                let _ = weak.update(cx, |app, cx| {
                    app.autoplay_in_flight = false;
                    let mut picked: Vec<Song> = match result {
                        Ok(songs) => songs
                            .into_iter()
                            .filter(|s| !exclude.contains(s.playable_id()))
                            .collect(),
                        Err(err) => {
                            tracing::warn!(%err, "Apple Music autoplay fetch failed");
                            Vec::new()
                        }
                    };
                    let from_catalog = !picked.is_empty();
                    if picked.is_empty() {
                        picked = app
                            .library
                            .songs
                            .iter()
                            .filter(|s| !exclude.contains(s.playable_id()))
                            .cloned()
                            .collect();
                    }
                    if picked.is_empty() {
                        picked = app.library.songs.clone();
                    }
                    if !picked.is_empty() {
                        if !from_catalog {
                            picked.shuffle(&mut rand::rng());
                        }
                        picked.truncate(12);
                        app.state.status_message = Some(if from_catalog {
                            format!("Autoplay: queued {} Apple Music tracks", picked.len())
                        } else {
                            format!(
                                "Autoplay (library fallback): queued {} tracks",
                                picked.len()
                            )
                        });
                        app.start_queue(&picked, 0, cx);
                    }
                });
            })
            .detach();
            return;
        }

        // Offline / demo fallback: shuffle tracks from local library.
        self.autoplay_in_flight = false;
        let mut fallback: Vec<Song> = self
            .library
            .songs
            .iter()
            .filter(|s| !exclude.contains(s.playable_id()))
            .cloned()
            .collect();
        if fallback.is_empty() {
            fallback = self.library.songs.clone();
        }
        if !fallback.is_empty() {
            fallback.shuffle(&mut rand::rng());
            fallback.truncate(12);
            self.state.status_message =
                Some(format!("Autoplay: queued {} library tracks", fallback.len()));
            self.start_queue(&fallback, 0, cx);
        }
    }

    /// Play a single song and queue the rest of the current list behind it.
    pub fn play_song(&mut self, songs: &[Song], index: usize, cx: &mut Context<Self>) {
        self.start_queue(songs, index, cx);
    }

    /// Play the library song at `index`.
    pub fn play_library_song(&mut self, index: usize, cx: &mut Context<Self>) {
        let songs = self.library.songs.clone();
        self.start_queue(&songs, index, cx);
    }

    /// Play the search result song at `index`.
    pub fn play_search_song(&mut self, index: usize, cx: &mut Context<Self>) {
        let songs = self.results.songs.clone();
        self.start_queue(&songs, index, cx);
    }

    /// Play the `index`-th card of the Home rotation.
    pub fn play_rotation_card(&mut self, index: usize, cx: &mut Context<Self>) {
        let cards = self.library.rotation(8);
        if let Some(card) = cards.get(index).cloned() {
            self.play_collection(&card, cx);
        }
    }

    /// Jump to a track already in the queue.
    pub fn play_queue_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.queue_items.len() {
            return;
        }
        let items = self.queue_items.clone();
        self.start_items(items, index, cx);
    }

    /// Index of the active queue item, as reported by the controller.
    pub fn queue_index(&self) -> Option<usize> {
        self.queue_index
    }

    /// Up Next as display rows, tinted with each album's artwork palette seed.
    pub fn up_next_rows(&self) -> Vec<crate::data::TrackRow> {
        self.state
            .up_next
            .iter()
            .map(|item| {
                let mut row = crate::data::TrackRow::from_queue_item(item);
                row.seed = self.seed_for_track(item);
                row
            })
            .collect()
    }

    /// Switch the Library segment tab.
    pub fn select_library_tab(&mut self, tab: crate::state::LibraryTab, cx: &mut Context<Self>) {
        self.state.library_tab = tab;
        self.save_session();
        self.prime_artwork(cx);
        cx.notify();
    }

    // ---- artwork ---------------------------------------------------------

    /// Prefetch thumbnails for all visible cards, track rows, and the active track.
    pub fn prime_artwork(&mut self, cx: &mut Context<Self>) {
        // Queue artwork in strict visibility priority so the active view
        // (currently playing track, open album/playlist, queue, search) never
        // gets stuck waiting behind hundreds of background library thumbnails.
        let mut urls: Vec<String> = Vec::new();
        if let Some(url) = self
            .state
            .now_playing
            .as_ref()
            .and_then(|now| now.item.artwork_url.clone())
        {
            urls.push(url);
        }
        if let Some(collection) = self.active_collection.as_ref() {
            if let Some(url) = collection.card.artwork.clone() {
                urls.push(url);
            }
            urls.extend(
                collection
                    .tracks
                    .iter()
                    .filter_map(|song| song.attributes.artwork.as_ref().map(|a| a.url.clone())),
            );
        }
        urls.extend(
            self.up_next_rows()
                .into_iter()
                .filter_map(|row| row.artwork),
        );
        urls.extend(
            self.results
                .track_rows(usize::MAX)
                .into_iter()
                .filter_map(|row| row.artwork),
        );
        urls.extend(
            self.results
                .cards(usize::MAX)
                .into_iter()
                .filter_map(|card| card.artwork),
        );
        urls.extend(self.feed.iter().filter_map(|card| card.artwork.clone()));
        if !self.demo_library {
            urls.extend(
                self.library
                    .cards(self.state.library_tab, usize::MAX)
                    .into_iter()
                    .filter_map(|card| card.artwork),
            );
            if self.state.route == Route::Home
                || (self.state.route == Route::Library
                    && self.state.library_tab == crate::state::LibraryTab::Songs)
            {
                urls.extend(
                    self.library
                        .track_rows(usize::MAX)
                        .into_iter()
                        .filter_map(|row| row.artwork),
                );
            }
            urls.extend(
                self.library
                    .rotation(usize::MAX)
                    .into_iter()
                    .filter_map(|card| card.artwork),
            );
        }
        for url in urls {
            self.ensure_artwork(url, cx);
        }
    }

    /// Download one artwork thumbnail in the background and record its path.
    fn ensure_artwork(&mut self, url: String, cx: &mut Context<Self>) {
        if self.artwork.contains(&url) || !self._artwork_in_flight.insert(url.clone()) {
            return;
        }
        let artwork = Artwork {
            width: None,
            height: None,
            url: url.clone(),
            bg_color: None,
            text_color1: None,
            text_color2: None,
            text_color3: None,
            text_color4: None,
        };
        let receiver = self.runtime.fetch_artwork(artwork, ARTWORK_SIZE);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                app._artwork_in_flight.remove(&url);
                match result {
                    Ok(path) => {
                        if app.artwork.insert(url, path) {
                            cx.notify();
                        }
                    }
                    // Offline or a broken CDN entry: keep the tonal placeholder.
                    Err(err) => tracing::debug!(%err, "artwork download failed"),
                }
            });
        })
        .detach();
    }

    // ---- search and library ---------------------------------------------

    /// Instant local results from the SQLite snapshot.
    pub fn refresh_search(&mut self) {
        self.results = match self.state.active_query().map(str::to_string) {
            Some(query) => self.library.search(&query, 50),
            None => SearchSnapshot::default(),
        };
    }

    /// Debounced live catalog search on top of the local results.
    pub fn schedule_live_search(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.state.active_query().map(str::to_string) else {
            self._search_task = None;
            return;
        };
        if !self.runtime.is_authenticated() {
            self._search_task = None;
            return;
        }

        self._search_task = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let Some(receiver) = weak
                .update(cx, |app, _cx| {
                    // A newer keystroke replaced this query; drop the request.
                    (app.state.active_query() == Some(query.as_str()))
                        .then(|| app.runtime.search_catalog(query.clone(), SEARCH_LIMIT))
                })
                .ok()
                .flatten()
            else {
                return;
            };

            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                match result {
                    Ok(snapshot) => {
                        if app.state.active_query() == Some(snapshot.query.as_str()) {
                            // The results list already shows the count; a toast per
                            // keystroke is noise.
                            app.results = snapshot;
                            app.prime_artwork(cx);
                        }
                    }
                    Err(err) => {
                        app.state.status_message = Some(format!("Catalog search failed: {err}"))
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Clipboard text for a paste keystroke, if this event is one.
    fn pasted_text(event: &KeyDownEvent, cx: &App) -> Option<String> {
        if !(event.keystroke.modifiers.control || event.keystroke.modifiers.platform) {
            return None;
        }
        if !event.keystroke.key.eq_ignore_ascii_case("v") {
            return None;
        }
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    }

    pub fn handle_search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = Self::pasted_text(event, cx) {
            self.state.search_query.push_str(&text);
            self.state.navigate(Route::Search);
            self.refresh_search();
            self.schedule_live_search(cx);
            cx.notify();
            return;
        }
        match event.keystroke.key.as_str() {
            "backspace" => {
                self.state.search_query.pop();
            }
            "escape" => {
                self.state.clear_search();
                if self.state.route == Route::Search {
                    self.state.navigate(Route::Library);
                }
                window.focus(&self.root_focus, cx);
            }
            "enter" => {
                if self.state.active_query().is_some() {
                    self.state.navigate(Route::Search);
                }
            }
            _ => {
                if !event.keystroke.modifiers.control
                    && let Some(text) = event.keystroke.key_char.as_ref()
                {
                    self.state.search_query.push_str(text);
                }
            }
        }
        if self.state.active_query().is_some() {
            self.state.navigate(Route::Search);
        } else if self.state.route == Route::Search {
            self.state.navigate(Route::Library);
        }
        self.refresh_search();
        self.prime_artwork(cx);
        self.schedule_live_search(cx);
        cx.notify();
    }

    pub fn clear_search_and_return(&mut self, cx: &mut Context<Self>) {
        self.state.clear_search();
        self.refresh_search();
        self.schedule_live_search(cx);
        if self.state.route == Route::Search {
            self.state.navigate(Route::Library);
        }
        cx.notify();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search_focus, cx);
        self.state.search_focused = true;
        cx.notify();
    }

    /// Pull the user's library from Apple Music and reload the SQLite cache.
    pub fn sync_library(&mut self, cx: &mut Context<Self>) {
        if !self.runtime.is_authenticated() {
            self.state.status_message =
                Some("Save your Music-User-Token in Settings to sync the library.".into());
            cx.notify();
            return;
        }
        self.state.status_message = Some("Syncing your Apple Music library…".into());

        let receiver = self.runtime.sync_library();
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                match result {
                    Ok(LibrarySyncReport {
                        songs,
                        albums,
                        artists,
                        playlists,
                        snapshot,
                    }) => {
                        app.library = snapshot;
                        app.demo_library = false;
                        app.tokens = app.tokens.with_seed(app.library.hero_seed());
                        app.state.status_message = Some(format!(
                            "Synced {songs} songs, {albums} albums, {artists} artists, and {playlists} playlists to the local cache."
                        ));
                        app.refresh_search();
                        app.prime_artwork(cx);
                    }
                    Err(err) => {
                        app.state.status_message = Some(format!("Library sync failed: {err}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Refresh the Home feed from recently played + heavy rotation.
    pub fn refresh_feed(&mut self, cx: &mut Context<Self>) {
        if !self.runtime.is_authenticated() {
            self.feed.clear();
            return;
        }
        let receiver = self.runtime.home_feed();
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                match result {
                    Ok(cards) => {
                        app.feed = cards;
                        app.prime_artwork(cx);
                    }
                    Err(err) => {
                        app.state.status_message = Some(format!("Home feed failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_lyrics(&mut self, item: &QueueItem, cx: &mut Context<Self>) {
        if !self.runtime.is_authenticated() {
            self.state.set_lyrics(demo_lyrics(&item.title));
            return;
        }

        let title = item.title.clone();
        let receiver = self.runtime.lyrics(item.track.clone());
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| match result {
                Ok(Some(lyrics)) if !lyrics.lines.is_empty() => {
                    app.state.set_lyrics(lyrics);
                    cx.notify();
                }
                Ok(_) => {
                    app.state.status_message =
                        Some(format!("No synced lyrics for this track ({title})."));
                    cx.notify();
                }
                Err(err) => {
                    // Apple reports a permissions error rather than an empty body
                    // when a token cannot read the lyrics entity, so surface it.
                    app.state.status_message =
                        Some(format!("No synced lyrics for this track: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Re-read the SQLite cache (filled by `am library --sync` or the Sync button).
    pub fn reload_from_cache(&mut self, cx: &mut Context<Self>) {
        match self.runtime.read_library() {
            Some(snapshot) if !snapshot.is_empty() => {
                let total = snapshot.total();
                self.library = snapshot;
                self.demo_library = false;
                self.refresh_search();
                self.prime_artwork(cx);
                self.state.status_message = Some(format!(
                    "Library refreshed from the local cache ({total} items)."
                ));
            }
            _ => {
                self.state.status_message =
                    Some("The local cache is empty; press Sync to pull your library.".into());
            }
        }
        cx.notify();
    }

    /// Clear the status toast.
    pub fn dismiss_status(&mut self, cx: &mut Context<Self>) {
        self.state.status_message = None;
        cx.notify();
    }

    // ---- settings --------------------------------------------------------

    /// Flip between the dark and light Material 3 Expressive schemes.
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.tokens = self.tokens.with_dark(!self.tokens.is_dark());
        self.save_session();
        cx.notify();
    }

    pub fn focus_token_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.token_focus, cx);
        self.state.settings_focused = true;
        cx.notify();
    }

    pub fn handle_token_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if let Some(text) = Self::pasted_text(event, cx) {
            // Tokens are pasted whole; never mix clipboard text into a partial entry.
            self.state.clear_token_input();
            self.state.push_token_text(&text);
            cx.notify();
            return;
        }
        match event.keystroke.key.as_str() {
            "backspace" => self.state.pop_token_char(),
            "escape" => self.state.clear_token_input(),
            "enter" => {
                self.connect_tokens(cx);
                return;
            }
            _ => {
                if !event.keystroke.modifiers.control
                    && let Some(text) = event.keystroke.key_char.as_ref()
                {
                    self.state.push_token_text(text);
                }
            }
        }
        cx.notify();
    }

    /// Save the typed Music-User-Token and hot-reload the backend and API client.
    pub fn connect_tokens(&mut self, cx: &mut Context<Self>) {
        if !self.state.token_ready() {
            self.state.status_message = Some("Paste your Music-User-Token first.".into());
            cx.notify();
            return;
        }
        let token = self.state.settings_token_input.trim().to_string();
        self.state.clear_token_input();
        self.state.status_message = Some("Saving credentials and starting the CDM backend…".into());

        let receiver = self.runtime.save_and_reload(token, None, None);
        cx.spawn(async move |weak, cx| {
            let result = await_task(receiver).await;
            let _ = weak.update(cx, |app, cx| {
                match result {
                    Ok(outcome) => {
                        let status = outcome.status.clone();
                        let storefront = outcome.storefront.clone();
                        app.runtime.apply_reload(outcome);
                        if let Some(storefront) = storefront {
                            app.storefront = storefront;
                        } else {
                            app.storefront = app.runtime.storefront();
                        }
                        app.state.status_message = Some(if status.is_live() {
                            "Connected — CDM playback is live. Press play to start streaming."
                                .to_string()
                        } else {
                            format!("Saved. {}", status.detail())
                        });
                        if status.is_live() {
                            app.stop_ticker();
                        }
                        // The replaced controller starts empty and at full volume.
                        app.state.set_status(PlaybackStatus::Stopped);
                        app.state.position_ms = 0;
                        let volume = app.state.volume;
                        drop(app.runtime.set_volume(volume));
                        app.refresh_snapshot(cx);
                        app.refresh_feed(cx);
                    }
                    Err(err) => app.state.status_message = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Toggle a dock-launched route (Now Playing): clicking the active one
    /// returns to the previous browse screen.
    fn toggle_dock_route(&mut self, target: Route, cx: &mut Context<Self>) {
        if self.state.route == target {
            let back = self.state.previous_route;
            self.state.navigate(back);
        } else {
            if !matches!(
                self.state.route,
                Route::NowPlaying | Route::Queue | Route::Lyrics | Route::Collection | Route::Settings
            ) {
                self.state.previous_route = self.state.route;
            }
            self.state.navigate(target);
        }
        self.prime_artwork(cx);
        cx.notify();
    }

    /// Toggle a right-hand sidebar panel (Lyrics or Queue).
    pub fn toggle_right_panel(&mut self, panel: RightPanel, cx: &mut Context<Self>) {
        let was = self.state.right_panel;
        self.state.toggle_right_panel(panel);
        if self.state.right_panel != RightPanel::None && self.state.right_panel != was {
            self.panel_anim_id = self.panel_anim_id.wrapping_add(1);
        }
        self.save_session();
        self.prime_artwork(cx);
        cx.notify();
    }

    /// Switch the right-hand sidebar panel directly.
    pub fn set_right_panel(&mut self, panel: RightPanel, cx: &mut Context<Self>) {
        self.state.right_panel = panel;
        self.save_session();
        self.prime_artwork(cx);
        cx.notify();
    }

    /// Close the right-hand sidebar panel.
    pub fn close_right_panel(&mut self, cx: &mut Context<Self>) {
        self.state.close_right_panel();
        self.save_session();
        cx.notify();
    }

    /// Measure lyric line `index` in unscrolled content coordinates (`(content_top, height)`).
    ///
    /// GPUI's `ScrollHandle::bounds_for_item` stores raw Taffy `layout_bounds`
    /// (unscrolled, relative to window origin), so subtracting `viewport.origin.y`
    /// directly yields exact content-space Y without adjusting for `offset().y`.
    fn lyric_line_rect(&self, index: usize) -> Option<(f32, f32)> {
        let child_ix = index + 1; // child 0 = top spacer, children 1..=N = lyric lines
        let viewport = self.lyrics_scroll.bounds();
        let item_bounds = self.lyrics_scroll.bounds_for_item(child_ix)?;
        let content_top = f32::from(item_bounds.origin.y - viewport.origin.y);
        let item_h = f32::from(item_bounds.size.height);
        Some((content_top, item_h))
    }

    /// Smoothly glide the highlight pill and scroll the lyrics viewport in lockstep at 60fps.
    pub fn scroll_lyric_into_view(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((to_top, to_h)) = self.lyric_line_rect(index) else {
            // Bounds not laid out yet (e.g. panel just opened): retry on next frame.
            self.lyric_hl_current = None;
            return;
        };

        let (from_top, from_h) = self.lyric_hl_current.unwrap_or((to_top, to_h));
        let from_scroll = (-f32::from(self.lyrics_scroll.offset().y)).max(0.0);
        let viewport_h = f32::from(self.lyrics_scroll.bounds().size.height);
        let max_scroll = f32::from(self.lyrics_scroll.max_offset().y).abs();
        let to_scroll = if self.state.lyrics_follow && viewport_h > 40.0 {
            (to_top + to_h * 0.5 - viewport_h * 0.36).clamp(0.0, max_scroll)
        } else {
            from_scroll
        };

        let pill_moved = (to_top - from_top).abs() > 0.5 || (to_h - from_h).abs() > 0.5;
        let scroll_moved = self.state.lyrics_follow && (to_scroll - from_scroll).abs() > 1.0;

        if !pill_moved && !scroll_moved {
            self.lyric_hl_current = Some((to_top, to_h));
            return;
        }

        let follow = self.state.lyrics_follow;
        let handle = self.lyrics_scroll.clone();
        self._lyric_anim_task = Some(cx.spawn(async move |weak, cx| {
            let steps: u32 = 20; // ~320ms @ 60fps
            for step in 1..=steps {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let t = step as f32 / steps as f32;
                let eased = 1.0 - (1.0 - t).powi(3);
                let cur_top = from_top + (to_top - from_top) * eased;
                let cur_h = from_h + (to_h - from_h) * eased;
                if follow && scroll_moved {
                    let sy = from_scroll + (to_scroll - from_scroll) * eased;
                    handle.set_offset(point(px(0.0), px(-sy)));
                }
                if weak
                    .update(cx, |app, cx| {
                        app.lyric_hl_current = Some((cur_top, cur_h));
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn go_top_route(&mut self, route: Route, cx: &mut Context<Self>) {
        if self.state.route != route {
            self.push_nav_history();
            self.nav_anim_id = self.nav_anim_id.wrapping_add(1);
        }
        if self.state.route == Route::Search {
            self.state.clear_search();
            self.refresh_search();
            self.schedule_live_search(cx);
        }
        self.state.navigate(route);
        self.prime_artwork(cx);
        cx.notify();
    }
}

impl Drop for AppleMusicApp {
    fn drop(&mut self) {
        self.save_session();
        self.runtime.shutdown();
    }
}

impl Render for AppleMusicApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = self.tokens;
        let active_lyric = self.state.display_lyric_index();
        if active_lyric != self.last_active_lyric {
            self.last_active_lyric = active_lyric;
            if let Some(ix) = active_lyric {
                self.scroll_lyric_into_view(ix, cx);
            } else {
                self.lyric_hl_current = None;
                self._lyric_anim_task = None;
            }
        } else if self.lyric_hl_current.is_none()
            && let Some(ix) = active_lyric
        {
            // First frame after the lyrics panel finishes laying out its items.
            if let Some(rect) = self.lyric_line_rect(ix) {
                self.lyric_hl_current = Some(rect);
                if self.state.lyrics_follow {
                    self.scroll_lyric_into_view(ix, cx);
                }
            }
        }
        self.state.search_focused = self.search_focus.is_focused(window);
        self.state.settings_focused = self.token_focus.is_focused(window);
        if !self.state.search_focused
            && !self.state.settings_focused
            && !self.playlist_modal_focus.is_focused(window)
            && self.create_playlist_modal.is_none()
            && !self.root_focus.is_focused(window)
        {
            window.focus(&self.root_focus, cx);
        }
        let viewport_w: f32 = window.viewport_size().width.into();
        let viewport_h: f32 = window.viewport_size().height.into();
        self.viewport_size = (viewport_w, viewport_h);
        let sidebar_w = if self.state.right_panel == RightPanel::None {
            0.0
        } else {
            360.0
        };
        self.content_width = (viewport_w - sidebar_w - 48.0).max(360.0);

        let screen = match self.state.route {
            Route::Home => views::home::render(self, &tokens, cx).into_any_element(),
            Route::Library => views::library::render(self, &tokens, cx).into_any_element(),
            Route::Search => views::search::render(self, &tokens, cx).into_any_element(),
            Route::NowPlaying => views::now_playing::render(self, &tokens, cx).into_any_element(),
            Route::Queue => views::queue::render(self, &tokens, cx).into_any_element(),
            Route::Lyrics => views::lyrics::render(self, &tokens, cx).into_any_element(),
            Route::Settings => views::settings::render(self, &tokens, cx).into_any_element(),
            Route::Collection => views::collection::render(self, &tokens, cx).into_any_element(),
        };

        // Floating overlay anchored over the bottom of the main workspace so
        // content scrolls cleanly behind the translucent dock capsule while the
        // right sidebar keeps full vertical height.
        let mut overlay = div()
            .absolute()
            .bottom_3()
            .left_5()
            .right_5()
            .flex()
            .flex_col()
            .items_center()
            .gap_2();

        if let Some(message) = self.state.status_message.clone() {
            let dismiss = cx.listener(
                |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.dismiss_status(cx),
            );
            overlay = overlay.child(status_toast(&tokens, &message, dismiss));
        }

        overlay = overlay.child(now_playing_dock(
            &tokens,
            &self.state,
            &self.dock,
            &self.artwork,
        ));

        let animated_screen = div()
            .size_full()
            .child(screen)
            .with_animation(
                ("route-enter", self.nav_anim_id),
                Animation::new(Duration::from_millis(180)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |el, delta| el.opacity(0.35 + 0.65 * delta).mt(px(8.0 * (1.0 - delta))),
            );

        let main_pane = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(animated_screen)
            .child(overlay);

        let mut workspace = div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(main_pane);

        match self.state.right_panel {
            RightPanel::Lyrics => {
                workspace = workspace.child(
                    div()
                        .h_full()
                        .flex()
                        .child(views::lyrics::render_sidebar(self, &tokens, cx))
                        .with_animation(
                            ("panel-enter", self.panel_anim_id),
                            Animation::new(Duration::from_millis(170))
                                .with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                            |el, delta| {
                                el.opacity(0.25 + 0.75 * delta)
                                    .ml(px(14.0 * (1.0 - delta)))
                            },
                        ),
                );
            }
            RightPanel::Queue => {
                workspace = workspace.child(
                    div()
                        .h_full()
                        .flex()
                        .child(views::queue::render_sidebar(self, &tokens, cx))
                        .with_animation(
                            ("panel-enter", self.panel_anim_id),
                            Animation::new(Duration::from_millis(170))
                                .with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                            |el, delta| {
                                el.opacity(0.25 + 0.75 * delta)
                                    .ml(px(14.0 * (1.0 - delta)))
                            },
                        ),
                );
            }
            RightPanel::None => {}
        }

        let on_key = cx.listener(
            |app: &mut AppleMusicApp, event: &KeyDownEvent, window, cx| {
                app.handle_global_key(event, window, cx);
            },
        );
        let on_mouse_back = cx.listener(
            |app: &mut AppleMusicApp, _event: &MouseDownEvent, _window, cx| {
                app.navigate_back(cx);
            },
        );
        let on_mouse_forward = cx.listener(
            |app: &mut AppleMusicApp, _event: &MouseDownEvent, _window, cx| {
                app.navigate_forward(cx);
            },
        );

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .h_full()
            .bg(tokens.canvas())
            .text_color(tokens.fg())
            .track_focus(&self.root_focus)
            .on_key_down(on_key)
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                on_mouse_back,
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                on_mouse_forward,
            )
            .child(top_bar(self, &tokens, cx))
            .child(workspace);

        if let Some(menu) = self.context_menu.clone() {
            root = root.child(render_context_menu(
                self,
                &menu,
                &tokens,
                self.viewport_size,
                cx,
            ));
        }
        if let Some(modal) = self.create_playlist_modal.clone() {
            root = root.child(render_create_playlist_modal(self, &modal, &tokens, cx));
        }

        root
    }
}

/// Minimal top bar: Home & Library icon pills on the left, Apple Music search
/// in the center, and Profile / Settings pill on the right.
fn top_bar(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> Div {
    let go_home = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.go_top_route(Route::Home, cx)
        },
    );
    let go_library = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.go_top_route(Route::Library, cx)
        },
    );
    let toggle_settings = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.toggle_dock_route(Route::Settings, cx);
        },
    );
    let focus = cx.listener(|app: &mut AppleMusicApp, _event: &ClickEvent, window, cx| {
        app.focus_search(window, cx)
    });
    let typed = cx.listener(
        |app: &mut AppleMusicApp, event: &KeyDownEvent, window, cx| {
            app.handle_search_key(event, window, cx)
        },
    );
    let clear = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.clear_search_and_return(cx);
        },
    );

    let on_home = app.state.route == Route::Home;
    let on_library = app.state.route == Route::Library;
    let on_settings = app.state.route == Route::Settings;
    let hover = tokens.fg().with_alpha(0.08);

    let home_fg = if on_home {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };
    let lib_fg = if on_library {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };

    let mut home_btn = div()
        .id("topbar-home")
        .flex()
        .items_center()
        .gap_2()
        .px_3p5()
        .py_1p5()
        .rounded(px(tokens.shape.full))
        .text_size(px(tokens.type_scale.title_small))
        .font_weight(if on_home {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(home_fg)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(go_home)
        .child(icon(Icon::House, 16.0, home_fg))
        .child("Home");
    if on_home {
        home_btn = home_btn.bg(tokens.accent_container());
    }

    let mut lib_btn = div()
        .id("topbar-library")
        .flex()
        .items_center()
        .gap_2()
        .px_3p5()
        .py_1p5()
        .rounded(px(tokens.shape.full))
        .text_size(px(tokens.type_scale.title_small))
        .font_weight(if on_library {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(lib_fg)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(go_library)
        .child(icon(Icon::Library, 16.0, lib_fg))
        .child("Library");
    if on_library {
        lib_btn = lib_btn.bg(tokens.accent_container());
    }

    let query = app.state.search_query.clone();
    let placeholder = if app.runtime.is_authenticated() {
        "Search Apple Music & Library\u{2026}"
    } else {
        "Search Library\u{2026}"
    };
    let cursor = if app.state.search_focused { "|" } else { "" };
    let field_text = if query.is_empty() {
        placeholder.to_string()
    } else {
        format!("{query}{cursor}")
    };

    let mut search_bar = div()
        .id("topbar-search")
        .flex()
        .items_center()
        .gap_2p5()
        .flex_1()
        .max_w(px(520.0))
        .h(px(38.0))
        .px_4()
        .rounded(px(tokens.shape.full))
        .bg(tokens.surface_low())
        .border_1()
        .border_color(if app.state.search_focused {
            tokens.accent()
        } else {
            tokens.outline_variant().with_alpha(0.6)
        })
        .cursor_text()
        .track_focus(&app.search_focus)
        .on_key_down(typed)
        .on_click(focus)
        .child(icon(Icon::Search, 15.0, tokens.fg_variant()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(tokens.type_scale.body_medium))
                .font_weight(if query.is_empty() {
                    FontWeight::NORMAL
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if query.is_empty() {
                    tokens.fg_variant()
                } else {
                    tokens.fg()
                })
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(field_text),
        );

    if !query.is_empty() {
        search_bar = search_bar.child(
            div()
                .id("topbar-search-clear")
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .size(px(22.0))
                .rounded(px(11.0))
                .bg(tokens.fg().with_alpha(0.08))
                .text_size(px(14.0))
                .text_color(tokens.fg_variant())
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    clear(event, window, cx);
                })
                .child(icon(Icon::Close, 13.0, tokens.fg_variant())),
        );
    }

    let username = std::env::var("USER")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "Settings".to_string());
    let initials: String = username
        .chars()
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();

    let mut profile_pill = div()
        .id("topbar-profile-settings")
        .flex()
        .items_center()
        .gap_2()
        .pl_1p5()
        .pr_3()
        .py_1()
        .rounded(px(tokens.shape.full))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(toggle_settings)
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded(px(14.0))
                .bg(tokens.accent())
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(tokens.on_accent())
                .child(initials),
        )
        .child(
            div()
                .text_size(px(tokens.type_scale.label_medium))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on_settings {
                    tokens.on_accent_container()
                } else {
                    tokens.fg()
                })
                .child(username),
        );
    if on_settings {
        profile_pill = profile_pill.bg(tokens.accent_container());
    }

    let can_back = !app.nav_back.is_empty();
    let can_forward = !app.nav_forward.is_empty();
    let go_back = cx.listener(|app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
        app.navigate_back(cx);
    });
    let go_forward = cx.listener(|app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
        app.navigate_forward(cx);
    });

    let mut back_btn = div()
        .id("topbar-back")
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded(px(15.0))
        .bg(tokens.fg().with_alpha(if can_back { 0.06 } else { 0.02 }))
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if can_back {
            tokens.fg()
        } else {
            tokens.fg_variant().with_alpha(0.35)
        })
        .child("\u{2190}");
    if can_back {
        back_btn = back_btn
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(go_back);
    }

    let mut fwd_btn = div()
        .id("topbar-forward")
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded(px(15.0))
        .bg(tokens.fg().with_alpha(if can_forward { 0.06 } else { 0.02 }))
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if can_forward {
            tokens.fg()
        } else {
            tokens.fg_variant().with_alpha(0.35)
        })
        .child("\u{2192}");
    if can_forward {
        fwd_btn = fwd_btn
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(go_forward);
    }

    let left_nav = div()
        .flex()
        .items_center()
        .gap_1p5()
        .flex_shrink_0()
        .child(back_btn)
        .child(fwd_btn)
        .child(div().w(px(4.0)))
        .child(home_btn)
        .child(lib_btn);

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .w_full()
        .px_5()
        .py_2p5()
        .bg(tokens.canvas())
        .border_b_1()
        .border_color(tokens.outline_variant().with_alpha(0.4))
        .child(left_nav)
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .min_w_0()
                .child(search_bar),
        )
        .child(div().flex().items_center().flex_shrink_0().child(profile_pill))
}

/// Compact, dismissible status pill shown between the screen and the dock.
fn status_toast(
    tokens: &M3Tokens,
    message: &str,
    dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let hover = tokens.fg().with_alpha(0.08);
    div().child(
        div()
            .occlude()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .min_w_0()
            .px_4()
            .py_2()
            .rounded(px(tokens.shape.full))
            .bg(tokens.surface_high())
            .border_1()
            .border_color(tokens.outline_variant())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(tokens.type_scale.label_medium))
                    .text_color(tokens.fg_variant())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(message.to_string()),
            )
            .child(
                div()
                    .id("status-dismiss")
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded(px(10.0))
                    .text_size(px(tokens.type_scale.label_large))
                    .text_color(tokens.fg_variant())
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(dismiss)
                    .child("\u{00D7}"),
            ),
    )
}

/// Launch the Material 3 Expressive window. Blocks until the last window closes.
pub fn run_gui() -> anyhow::Result<()> {
    gpui_platform::application()
        .with_assets(EmbeddedAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
            cx.open_window(
                WindowOptions::default()
                    .window_bounds(WindowBounds::Windowed(bounds))
                    .app_id("apple-music-rs".to_string())
                    .titlebar(TitlebarOptions {
                        title: Some("Apple Music".into()),
                        ..Default::default()
                    }),
                |window, cx| cx.new(|cx| AppleMusicApp::new(window, cx)),
            )
            .expect("failed to open the apple-music-rs window");
            cx.activate(true);
        });
    Ok(())
}

/// Kept for tests and callers that want the repeat label without a window.
pub use crate::views::app_repeat_label;

#[cfg(test)]
mod tests {
    use super::*;
    use am_core::RepeatMode;

    #[test]
    fn repeat_labels_are_exported_from_the_app_root() {
        assert_eq!(app_repeat_label(RepeatMode::Off), "Repeat off");
        assert_eq!(app_repeat_label(RepeatMode::All), "Repeat all");
        assert_eq!(app_repeat_label(RepeatMode::One), "Repeat one");
    }
}
