//! Front-end navigation and transport state, independent of the gpui render layer.
//!
//! Everything here is plain data plus pure transitions, which keeps the expressive
//! UI testable without opening a window or a GPU surface.

use crate::theme::Rgb8;
use am_api::SyncedLyrics;
use am_core::{PlaybackStatus, QueueItem, RepeatMode};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// Top-level destinations plus drill-down detail routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Route {
    Home,
    #[default]
    Library,
    Search,
    NowPlaying,
    Queue,
    Lyrics,
    Settings,
    /// Drill-down detail view for an Album, Playlist, or Artist.
    Collection,
}

/// Active tab inside the Queue sidebar panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum QueueTab {
    #[default]
    UpNext,
    History,
}

/// Optional right-hand sidebar panel toggled from the player dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RightPanel {
    #[default]
    None,
    Lyrics,
    Queue,
}

impl Route {
    /// All top-level routes (used by tests and keyboard/deep navigation).
    pub const ALL: [Route; 7] = [
        Route::Home,
        Route::Library,
        Route::Search,
        Route::NowPlaying,
        Route::Queue,
        Route::Lyrics,
        Route::Settings,
    ];

    /// Primary browse destinations shown at the top of the navigation rail.
    /// Now Playing, Queue, and Lyrics live in the floating player dock, and
    /// Settings lives in the bottom profile pill.
    pub const RAIL_PRIMARY: [Route; 3] = [Route::Home, Route::Library, Route::Search];

    pub fn label(self) -> &'static str {
        match self {
            Route::Home => "Home",
            Route::Library => "Library",
            Route::Search => "Search",
            Route::NowPlaying => "Now Playing",
            Route::Queue => "Queue",
            Route::Lyrics => "Lyrics",
            Route::Settings => "Settings",
            Route::Collection => "Collection",
        }
    }

    /// Glyph shown in the navigation rail pill.
    pub fn glyph(self) -> &'static str {
        match self {
            Route::Home => "\u{2302}",
            Route::Library => "\u{2263}",
            Route::Search => "\u{2315}",
            Route::NowPlaying => "\u{25B6}",
            Route::Queue => "\u{2630}",
            Route::Lyrics => "\u{266B}",
            Route::Settings => "\u{2699}",
            Route::Collection => "\u{25A6}",
        }
    }
}

/// Segmented pill tabs inside the Library screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum LibraryTab {
    #[default]
    Albums,
    Songs,
    Artists,
    Playlists,
}

impl LibraryTab {
    pub const ALL: [LibraryTab; 4] = [
        LibraryTab::Albums,
        LibraryTab::Songs,
        LibraryTab::Artists,
        LibraryTab::Playlists,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LibraryTab::Songs => "Songs",
            LibraryTab::Albums => "Albums",
            LibraryTab::Artists => "Artists",
            LibraryTab::Playlists => "Playlists",
        }
    }
}

/// The track currently loaded into the transport, plus the palette it seeds.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub item: QueueItem,
    /// Seed color derived from the track artwork (see [`M3Theme::seed_from_artwork`]).
    pub seed: Rgb8,
}

impl NowPlaying {
    pub fn new(item: QueueItem, seed: Rgb8) -> Self {
        Self { item, seed }
    }

    pub fn title(&self) -> &str {
        &self.item.title
    }

    pub fn artist(&self) -> &str {
        &self.item.artist
    }

    pub fn album(&self) -> &str {
        &self.item.album
    }

    pub fn duration_ms(&self) -> u64 {
        self.item.duration_ms.unwrap_or(0)
    }
}

/// Navigation, transport, queue, and lyrics state for the whole window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiState {
    pub route: Route,
    /// Route to return to when leaving a drill-down view (e.g. Album/Playlist detail).
    pub previous_route: Route,
    /// Active right-hand sidebar panel (Lyrics or Queue), if open.
    pub right_panel: RightPanel,
    /// Active tab inside the Queue panel (Up Next or History).
    pub queue_tab: QueueTab,
    pub library_tab: LibraryTab,
    pub search_query: String,
    pub search_focused: bool,
    /// Keep the lyrics panel scrolled to the active line.
    pub lyrics_follow: bool,
    pub status: PlaybackStatus,
    pub volume: f32,
    pub position_ms: u64,
    /// Loaded/buffered duration in milliseconds (for the seekbar buffer bar).
    pub buffered_ms: u64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// When enabled, automatically queues similar/library tracks when the queue runs out.
    pub autoplay: bool,
    /// Locally tracked favorite track & album IDs (synced with Apple Music ratings API).
    pub favorites: HashSet<String>,
    pub now_playing: Option<NowPlaying>,
    /// Up Next list, excluding the active track.
    pub up_next: Vec<QueueItem>,
    /// Recently played tracks (oldest first in controller; displayed newest first).
    pub queue_history: Vec<QueueItem>,
    pub lyrics: Option<SyncedLyrics>,
    /// Live drag preview fraction while the user drags the seekbar handle.
    pub dragging_seek: Option<f32>,
    /// Whether the user is actively dragging the volume slider.
    pub dragging_volume: bool,
    /// Transient line shown in the app's status strip (sync errors, backend notes).
    pub status_message: Option<String>,
    /// Music-User-Token being typed into Settings.
    pub settings_token_input: String,
    /// Whether the Settings token field holds keyboard focus.
    pub settings_focused: bool,
}

impl UiState {
    pub fn new() -> Self {
        Self {
            route: Route::Library,
            previous_route: Route::Library,
            right_panel: RightPanel::None,
            queue_tab: QueueTab::UpNext,
            library_tab: LibraryTab::Albums,
            search_query: String::new(),
            search_focused: false,
            lyrics_follow: true,
            status: PlaybackStatus::Stopped,
            volume: 0.8,
            position_ms: 0,
            buffered_ms: 0,
            shuffle: false,
            repeat: RepeatMode::Off,
            autoplay: false,
            favorites: HashSet::new(),
            now_playing: None,
            up_next: Vec::new(),
            queue_history: Vec::new(),
            lyrics: None,
            dragging_seek: None,
            dragging_volume: false,
            status_message: None,
            settings_token_input: String::new(),
            settings_focused: false,
        }
    }

    pub fn navigate(&mut self, route: Route) {
        self.route = route;
    }

    /// Toggle a right-hand sidebar panel: clicking the active panel closes it,
    /// clicking the other panel switches to it.
    pub fn toggle_right_panel(&mut self, panel: RightPanel) {
        if self.right_panel == panel {
            self.right_panel = RightPanel::None;
        } else {
            self.right_panel = panel;
        }
    }

    pub fn close_right_panel(&mut self) {
        self.right_panel = RightPanel::None;
    }

    /// Move the library segment left (`-1`) or right (`+1`), wrapping around.
    pub fn cycle_library_tab(&mut self, delta: i32) {
        let tabs = LibraryTab::ALL;
        let current = tabs
            .iter()
            .position(|tab| *tab == self.library_tab)
            .unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(tabs.len() as i32) as usize;
        self.library_tab = tabs[next];
    }

    pub fn set_search_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
    }

    pub fn clear_search(&mut self) {
        self.search_query.clear();
        self.search_focused = false;
    }

    /// Trimmed query, or `None` when the search field is effectively empty.
    pub fn active_query(&self) -> Option<&str> {
        let trimmed = self.search_query.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    pub fn is_playing(&self) -> bool {
        matches!(
            self.status,
            PlaybackStatus::Playing | PlaybackStatus::Buffering
        )
    }

    /// Flip between playing and paused, promoting `Stopped` to `Playing`.
    pub fn toggle_play_pause(&mut self) {
        self.status = match self.status {
            PlaybackStatus::Playing => PlaybackStatus::Paused,
            PlaybackStatus::Paused | PlaybackStatus::Stopped => PlaybackStatus::Playing,
            PlaybackStatus::Buffering => PlaybackStatus::Playing,
        };
    }

    pub fn set_status(&mut self, status: PlaybackStatus) {
        self.status = status;
    }

    /// Clamp and store output volume. Non-finite input falls back to silence.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn volume_percent(&self) -> u32 {
        (self.volume * 100.0).round() as u32
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.cycle();
    }

    pub fn duration_ms(&self) -> u64 {
        self.now_playing
            .as_ref()
            .map(NowPlaying::duration_ms)
            .unwrap_or(0)
    }

    /// Absolute position clamped to the active track duration (when known).
    pub fn set_position_ms(&mut self, position_ms: u64) {
        let duration = self.duration_ms();
        self.position_ms = if duration > 0 {
            position_ms.min(duration)
        } else {
            position_ms
        };
    }

    /// Advance the playhead by `elapsed_ms` while playing; clamps at track end.
    pub fn tick(&mut self, elapsed_ms: u64) -> bool {
        if !self.is_playing() {
            return false;
        }
        let duration = self.duration_ms();
        let next = self.position_ms.saturating_add(elapsed_ms);
        let next = if duration > 0 {
            next.min(duration)
        } else {
            next
        };
        if next == self.position_ms {
            return false;
        }
        self.position_ms = next;
        true
    }

    /// Playhead as a `0.0..=1.0` fraction for the wavy seekbar.
    pub fn seek_fraction(&self) -> f32 {
        if let Some(preview) = self.dragging_seek {
            return preview.clamp(0.0, 1.0);
        }
        let duration = self.duration_ms();
        if duration == 0 {
            0.0
        } else {
            (self.position_ms as f32 / duration as f32).clamp(0.0, 1.0)
        }
    }

    /// Map a `0.0..=1.0` fraction from the seekbar onto a millisecond position.
    pub fn seek_to_fraction(&mut self, fraction: f32) -> u64 {
        let duration = self.duration_ms();
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let position = (duration as f32 * fraction).round() as u64;
        self.set_position_ms(position);
        self.position_ms
    }

    /// Load a new track, resetting the playhead and lyrics.
    pub fn set_now_playing(&mut self, item: QueueItem, seed: Rgb8) {
        self.position_ms = 0;
        self.buffered_ms = 0;
        self.lyrics = None;
        self.now_playing = Some(NowPlaying::new(item, seed));
    }

    pub fn set_buffered_ms(&mut self, ms: u64) {
        let duration = self.duration_ms();
        self.buffered_ms = if duration == 0 { ms } else { ms.min(duration) };
    }

    pub fn buffered_fraction(&self) -> f32 {
        let duration = self.duration_ms();
        if duration == 0 {
            0.0
        } else {
            (self.buffered_ms as f32 / duration as f32).clamp(0.0, 1.0)
        }
    }

    pub fn set_up_next(&mut self, items: Vec<QueueItem>) {
        self.up_next = items;
    }

    pub fn set_lyrics(&mut self, lyrics: SyncedLyrics) {
        self.lyrics = Some(lyrics);
    }
    /// Index of the lyric line covering the playhead.
    pub fn active_lyric_index(&self) -> Option<usize> {
        self.lyrics
            .as_ref()
            .and_then(|lyrics| lyrics.active_line_index(self.position_ms))
    }

    /// Sticky lyric index for display: stays on the most recently started line
    /// across gaps between lines so the highlight never flickers or disappears.
    pub fn display_lyric_index(&self) -> Option<usize> {
        let lyrics = self.lyrics.as_ref()?;
        if let Some(exact) = lyrics.active_line_index(self.position_ms) {
            return Some(exact);
        }
        lyrics
            .lines
            .iter()
            .rposition(|line| self.position_ms >= line.start_ms)
    }

    /// Text of the active lyric line, if the current track has synced lyrics.
    pub fn active_lyric(&self) -> Option<&str> {
        let index = self.active_lyric_index()?;
        self.lyrics
            .as_ref()
            .and_then(|lyrics| lyrics.lines.get(index))
            .map(|line| line.text.as_str())
    }

    /// Format the playhead as `m:ss`.
    pub fn position_label(&self) -> String {
        let ms = match self.dragging_seek {
            Some(preview) => (self.duration_ms() as f32 * preview.clamp(0.0, 1.0)).round() as u64,
            None => self.position_ms,
        };
        format_duration(ms)
    }

    pub fn duration_label(&self) -> String {
        format_duration(self.duration_ms())
    }

    // ---- settings ---------------------------------------------------------

    /// Append typed text to the Settings token field.
    pub fn push_token_text(&mut self, text: &str) {
        self.settings_token_input.push_str(text);
    }

    /// Remove the last typed character from the Settings token field.
    pub fn pop_token_char(&mut self) {
        self.settings_token_input.pop();
    }

    pub fn clear_token_input(&mut self) {
        self.settings_token_input.clear();
        self.settings_focused = false;
    }

    /// Whether the typed token can be submitted.
    pub fn token_ready(&self) -> bool {
        !self.settings_token_input.trim().is_empty()
    }

    /// Masked rendering of the typed token, so it is never shown on screen.
    pub fn token_display(&self) -> String {
        let trimmed = self.settings_token_input.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let masked = "\u{2022}".repeat(trimmed.chars().count().min(12));
        format!("{masked}  ({} chars)", trimmed.chars().count())
    }
}

/// Render milliseconds as `m:ss` (or `h:mm:ss` past an hour).
pub fn format_duration(ms: u64) -> String {
    let total_seconds = ms / 1_000;
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3_600;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Persistent session state saved across restarts (`session.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionState {
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub autoplay: bool,
    pub favorites: Vec<String>,
    pub dark_mode: bool,
    pub library_tab: LibraryTab,
    pub right_panel: RightPanel,
    pub lyrics_follow: bool,
    pub queue_items: Vec<QueueItem>,
    pub queue_index: Option<usize>,
    pub position_ms: u64,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            volume: 0.8,
            shuffle: false,
            repeat: RepeatMode::Off,
            autoplay: false,
            favorites: Vec::new(),
            dark_mode: true,
            library_tab: LibraryTab::Albums,
            right_panel: RightPanel::None,
            lyrics_follow: true,
            queue_items: Vec::new(),
            queue_index: None,
            position_ms: 0,
        }
    }
}

impl SessionState {
    /// Load a saved session from `path`, falling back to defaults if missing or invalid.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut session: Self = serde_json::from_str(&raw).unwrap_or_default();
        session.volume = if session.volume.is_finite() {
            session.volume.clamp(0.0, 1.0)
        } else {
            0.8
        };
        if let Some(idx) = session.queue_index
            && idx >= session.queue_items.len()
        {
            session.queue_index = (!session.queue_items.is_empty()).then_some(0);
        }
        session
    }

    /// Atomically persist the session to `path`.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_api::LyricLine;
    use am_playback::TrackRef;

    fn queue_item(id: &str, title: &str, duration_ms: Option<u64>) -> QueueItem {
        QueueItem::new(
            TrackRef::catalog(id, "us"),
            title,
            "Artist",
            "Album",
            duration_ms,
        )
    }

    fn lyrics() -> SyncedLyrics {
        SyncedLyrics {
            lines: vec![
                LyricLine {
                    start_ms: 0,
                    end_ms: 2_000,
                    text: "first line".into(),
                },
                LyricLine {
                    start_ms: 2_000,
                    end_ms: 4_000,
                    text: "second line".into(),
                },
                LyricLine {
                    start_ms: 4_000,
                    end_ms: 6_000,
                    text: "third line".into(),
                },
            ],
        }
    }

    #[test]
    fn defaults_to_library_with_no_search() {
        let state = UiState::new();
        assert_eq!(state.route, Route::Library);
        assert_eq!(state.right_panel, RightPanel::None);
        assert_eq!(state.library_tab, LibraryTab::Albums);
        assert_eq!(state.active_query(), None);
        assert!(!state.is_playing());
        assert_eq!(state.volume_percent(), 80);
    }

    #[test]
    fn right_panel_toggles_and_switches() {
        let mut state = UiState::new();
        assert_eq!(state.right_panel, RightPanel::None);
        state.toggle_right_panel(RightPanel::Lyrics);
        assert_eq!(state.right_panel, RightPanel::Lyrics);
        state.toggle_right_panel(RightPanel::Queue);
        assert_eq!(state.right_panel, RightPanel::Queue);
        state.toggle_right_panel(RightPanel::Queue);
        assert_eq!(state.right_panel, RightPanel::None);
    }

    #[test]
    fn routes_are_unique_and_labeled() {
        let mut seen = Vec::new();
        for route in Route::ALL {
            assert!(!route.label().is_empty());
            assert!(!route.glyph().is_empty());
            assert!(!seen.contains(&route));
            seen.push(route);
        }
        assert_eq!(seen.len(), Route::ALL.len());
    }

    #[test]
    fn navigation_updates_active_route() {
        let mut state = UiState::new();
        state.navigate(Route::Queue);
        assert_eq!(state.route, Route::Queue);
        state.navigate(Route::Home);
        assert_eq!(state.route, Route::Home);
    }

    #[test]
    fn library_tabs_cycle_and_wrap() {
        let mut state = UiState::new();
        state.cycle_library_tab(1);
        assert_eq!(state.library_tab, LibraryTab::Songs);
        state.cycle_library_tab(1);
        assert_eq!(state.library_tab, LibraryTab::Artists);
        state.cycle_library_tab(-1);
        assert_eq!(state.library_tab, LibraryTab::Songs);
        state.cycle_library_tab(-2);
        assert_eq!(state.library_tab, LibraryTab::Playlists);
        state.cycle_library_tab(1);
        assert_eq!(state.library_tab, LibraryTab::Albums);
    }

    #[test]
    fn search_query_trims_and_clears() {
        let mut state = UiState::new();
        state.set_search_query("   ");
        assert_eq!(state.active_query(), None);
        state.set_search_query("  daft punk  ");
        assert_eq!(state.active_query(), Some("daft punk"));
        state.search_focused = true;
        state.clear_search();
        assert_eq!(state.active_query(), None);
        assert!(!state.search_focused);
    }

    #[test]
    fn play_pause_toggles_through_states() {
        let mut state = UiState::new();
        assert_eq!(state.status, PlaybackStatus::Stopped);
        state.toggle_play_pause();
        assert_eq!(state.status, PlaybackStatus::Playing);
        state.toggle_play_pause();
        assert_eq!(state.status, PlaybackStatus::Paused);
        state.set_status(PlaybackStatus::Buffering);
        state.toggle_play_pause();
        assert_eq!(state.status, PlaybackStatus::Playing);
    }

    #[test]
    fn volume_is_clamped() {
        let mut state = UiState::new();
        state.set_volume(1.5);
        assert_eq!(state.volume, 1.0);
        state.set_volume(-2.0);
        assert_eq!(state.volume, 0.0);
        state.set_volume(f32::NAN);
        assert_eq!(state.volume, 0.0);
        state.set_volume(0.42);
        assert_eq!(state.volume_percent(), 42);
    }

    #[test]
    fn shuffle_and_repeat_cycle() {
        let mut state = UiState::new();
        assert!(!state.shuffle);
        state.toggle_shuffle();
        assert!(state.shuffle);
        state.toggle_shuffle();
        assert!(!state.shuffle);

        assert_eq!(state.repeat, RepeatMode::Off);
        state.cycle_repeat();
        assert_eq!(state.repeat, RepeatMode::All);
        state.cycle_repeat();
        assert_eq!(state.repeat, RepeatMode::One);
        state.cycle_repeat();
        assert_eq!(state.repeat, RepeatMode::Off);
    }

    #[test]
    fn playhead_advances_only_while_playing() {
        let mut state = UiState::new();
        state.set_now_playing(queue_item("1", "Track", Some(3_000)), Rgb8::new(1, 2, 3));
        assert!(!state.tick(500));
        assert_eq!(state.position_ms, 0);

        state.set_status(PlaybackStatus::Playing);
        assert!(state.tick(500));
        assert_eq!(state.position_ms, 500);
        assert!(state.tick(1_000));
        assert_eq!(state.position_ms, 1_500);

        // Clamps at the end and stops reporting changes.
        assert!(state.tick(10_000));
        assert_eq!(state.position_ms, 3_000);
        assert!(!state.tick(1_000));
        assert_eq!(state.position_ms, 3_000);
    }

    #[test]
    fn seek_fraction_maps_both_ways() {
        let mut state = UiState::new();
        state.set_now_playing(queue_item("1", "Track", Some(4_000)), Rgb8::new(1, 2, 3));
        assert_eq!(state.seek_fraction(), 0.0);

        state.set_position_ms(1_000);
        assert!((state.seek_fraction() - 0.25).abs() < f32::EPSILON);

        assert_eq!(state.seek_to_fraction(0.5), 2_000);
        assert_eq!(state.position_ms, 2_000);
        assert_eq!(state.seek_to_fraction(2.0), 4_000);
        assert_eq!(state.seek_to_fraction(-1.0), 0);
        assert_eq!(state.seek_to_fraction(f32::NAN), 0);
    }

    #[test]
    fn position_clamps_to_duration() {
        let mut state = UiState::new();
        state.set_now_playing(queue_item("1", "Track", Some(2_000)), Rgb8::new(1, 2, 3));
        state.set_position_ms(99_000);
        assert_eq!(state.position_ms, 2_000);

        // Unknown duration leaves the value untouched.
        let mut state = UiState::new();
        state.set_now_playing(queue_item("2", "Stream", None), Rgb8::new(1, 2, 3));
        state.set_position_ms(99_000);
        assert_eq!(state.position_ms, 99_000);
        assert_eq!(state.seek_fraction(), 0.0);
    }

    #[test]
    fn active_lyric_tracks_position() {
        let mut state = UiState::new();
        state.set_now_playing(queue_item("1", "Track", Some(8_000)), Rgb8::new(1, 2, 3));
        assert_eq!(state.active_lyric(), None);

        state.set_lyrics(lyrics());
        state.set_position_ms(0);
        assert_eq!(state.active_lyric_index(), Some(0));
        assert_eq!(state.active_lyric(), Some("first line"));

        state.set_position_ms(2_500);
        assert_eq!(state.active_lyric(), Some("second line"));

        state.set_position_ms(5_000);
        assert_eq!(state.active_lyric(), Some("third line"));

        // Past the final line nothing is highlighted.
        state.set_position_ms(7_000);
        assert_eq!(state.active_lyric_index(), None);
        assert_eq!(state.active_lyric(), None);
    }

    #[test]
    fn loading_a_track_resets_playhead_and_lyrics() {
        let mut state = UiState::new();
        state.set_now_playing(queue_item("1", "A", Some(5_000)), Rgb8::new(1, 2, 3));
        state.set_lyrics(lyrics());
        state.set_position_ms(3_000);
        assert!(state.active_lyric().is_some());

        state.set_now_playing(queue_item("2", "B", Some(9_000)), Rgb8::new(9, 8, 7));
        assert_eq!(state.position_ms, 0);
        assert!(state.lyrics.is_none());
        assert_eq!(state.duration_ms(), 9_000);
        assert_eq!(state.now_playing.unwrap().seed, Rgb8::new(9, 8, 7));
    }

    #[test]
    fn duration_labels_are_human_readable() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(1_000), "0:01");
        assert_eq!(format_duration(65_000), "1:05");
        assert_eq!(format_duration(3_600_000), "1:00:00");
        assert_eq!(format_duration(3_723_000), "1:02:03");
    }

    #[test]
    fn up_next_is_stored_without_the_active_track() {
        let mut state = UiState::new();
        state.set_up_next(vec![
            queue_item("2", "Next", Some(1_000)),
            queue_item("3", "Later", Some(1_000)),
        ]);
        assert_eq!(state.up_next.len(), 2);
        assert_eq!(state.up_next[0].title, "Next");
    }

    #[test]
    fn settings_is_a_reachable_rail_destination() {
        let mut state = UiState::new();
        state.navigate(Route::Settings);
        assert_eq!(state.route, Route::Settings);
        assert_eq!(Route::Settings.label(), "Settings");
        assert!(!Route::Settings.glyph().is_empty());
        assert!(Route::ALL.contains(&Route::Settings));
        assert_eq!(Route::ALL.len(), 7);
        assert_eq!(Route::ALL[Route::ALL.len() - 1], Route::Settings);
    }

    #[test]
    fn settings_token_input_is_typed_and_masked() {
        let mut state = UiState::new();
        assert!(!state.token_ready());
        assert_eq!(state.token_display(), "");

        state.push_token_text("AbC");
        state.push_token_text("dEf");
        assert!(state.token_ready());
        assert_eq!(state.settings_token_input, "AbCdEf");
        assert!(!state.token_display().contains("AbCdEf"));
        assert!(state.token_display().ends_with("(6 chars)"));

        state.pop_token_char();
        assert_eq!(state.settings_token_input, "AbCdE");

        // Whitespace-only input never submits.
        state.clear_token_input();
        state.push_token_text("   ");
        assert!(!state.token_ready());

        // Long tokens are masked but keep their reported length.
        state.clear_token_input();
        state.push_token_text(&"x".repeat(40));
        assert!(state.token_display().ends_with("(40 chars)"));
    }

    #[test]
    fn session_state_round_trips_on_disk() {
        let dir = std::env::temp_dir().join(format!(
            "am-ui-session-test-{}",
            std::process::id()
        ));
        let path = dir.join("session.json");
        let original = SessionState {
            volume: 0.42,
            shuffle: true,
            repeat: RepeatMode::All,
            autoplay: true,
            favorites: vec!["123".into()],
            dark_mode: false,
            library_tab: LibraryTab::Songs,
            right_panel: RightPanel::Lyrics,
            lyrics_follow: false,
            queue_items: vec![
                queue_item("10", "Track A", Some(180_000)),
                queue_item("20", "Track B", Some(210_000)),
            ],
            queue_index: Some(1),
            position_ms: 45_000,
        };
        original.save(&path).expect("save session");
        let loaded = SessionState::load(&path);
        assert_eq!(loaded, original);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
