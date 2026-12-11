//! Expressive floating "now playing" dock pinned above the window bottom.
//!
//! The play/pause control morphs between a circle (paused) and a pill (playing),
//! which is the signature Material 3 Expressive shape transition. It lives in a
//! fixed-width slot so Prev/Next never shift sideways when the shape changes.

use crate::components::icons::{Icon, icon};
use crate::components::seekbar::{DragEnd, FractionChange, expressive_seekbar, volume_slider};
use crate::components::widgets::artwork_view;
use crate::runtime::ArtworkMap;
use crate::state::UiState;
use crate::theme::AlphaExt;
use crate::theme::M3Tokens;
use gpui::{App, Div, FontWeight, Stateful, Window, div, prelude::*, px};
use std::rc::Rc;

/// A click handler shared by the dock's controls.
pub type Handler = Rc<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// Attach a shared click handler to a stateful element.
pub fn attach(element: Stateful<Div>, handler: Handler) -> Stateful<Div> {
    element.on_click(move |event, window, cx| handler(event, window, cx))
}

/// Everything the dock can trigger. Built once by the app root view.
#[derive(Clone)]
pub struct DockActions {
    pub play_pause: Handler,
    pub next: Handler,
    pub previous: Handler,
    pub shuffle: Handler,
    pub repeat: Handler,
    pub open_now_playing: Handler,
    pub toggle_lyrics: Handler,
    pub toggle_queue: Handler,
    pub toggle_favorite: Handler,
    pub toggle_autoplay: Handler,
    pub seek_preview: FractionChange,
    pub seek: FractionChange,
    pub volume_start: FractionChange,
    pub volume: FractionChange,
    pub volume_end: DragEnd,
}

/// Size of the compact M3 Expressive play/pause button (circle ↔ rounded square).
const PLAY_SIZE: f32 = 36.0;

/// Compact, full-height-artwork floating capsule dock:
/// - Left: full-height `58px` rounded album art (click → Now Playing).
/// - Right column:
///   - Top: Track Title / Artist · `|◀ ▶ ▶|` transport · Lyrics / Queue / Volume.
///   - Bottom: inline `1:24` — wavy seekbar with buffer indicator — `4:40`.
pub fn now_playing_dock(
    tokens: &M3Tokens,
    state: &UiState,
    actions: &DockActions,
    artwork: &ArtworkMap,
) -> Div {
    let (title, artist, seed, artwork_url) = match state.now_playing.as_ref() {
        Some(now) => (
            now.title().to_string(),
            now.artist().to_string(),
            now.seed,
            now.item.artwork_url.clone(),
        ),
        None => (
            "Nothing playing".to_string(),
            String::new(),
            tokens.theme.seed,
            None,
        ),
    };
    let open_art = actions.open_now_playing.clone();
    let open_text = actions.open_now_playing.clone();

    let fav_active = state
        .now_playing
        .as_ref()
        .is_some_and(|now| state.favorites.contains(&now.item.track.track_id));
    let has_track = state.now_playing.is_some();

    let right_column = div()
        .flex()
        .flex_col()
        .justify_between()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .id("dock-identity")
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .on_click(move |event, window, cx| open_text(event, window, cx))
                        .child(identity_text(
                            tokens,
                            title,
                            artist,
                            has_track,
                            fav_active,
                            actions.toggle_favorite.clone(),
                        )),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(transport_controls(tokens, state, actions)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(utility_block(tokens, state, actions)),
                ),
        )
        .child(progress_row(tokens, state, actions));

    div()
        .occlude()
        .flex()
        .items_center()
        .gap_3p5()
        .w_full()
        .max_w(px(880.0))
        .mx_auto()
        .p_2p5()
        .pr_4()
        .rounded(px(tokens.shape.extra_large))
        .bg(tokens.surface_low().with_alpha(0.95))
        .border_1()
        .border_color(tokens.outline_variant().with_alpha(0.55))
        .shadow_xl()
        .child(
            div()
                .id("dock-artwork")
                .flex_shrink_0()
                .cursor_pointer()
                .rounded(px(tokens.shape.large))
                .on_click(move |event, window, cx| open_art(event, window, cx))
                .child(artwork_view(
                    artwork,
                    artwork_url.as_deref(),
                    seed,
                    58.0,
                    tokens.shape.large,
                    "\u{266B}",
                )),
        )
        .child(right_column)
}

/// Track title (with inline favorite icon) over artist, both clamped to a single line.
/// The artist line is dropped while idle so "Nothing playing" sits optically centred.
fn identity_text(
    tokens: &M3Tokens,
    title: String,
    artist: String,
    has_track: bool,
    fav_active: bool,
    on_favorite: Handler,
) -> Div {
    let mut title_row = div()
        .flex()
        .items_center()
        .gap_1p5()
        .w_full()
        .min_w_0()
        .child(
            div()
                .min_w_0()
                .text_size(px(tokens.type_scale.title_medium))
                .line_height(px(19.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.fg())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title),
        );

    if has_track {
        let fav_color = if fav_active {
            tokens.accent()
        } else {
            tokens.fg_variant().with_alpha(0.75)
        };
        let hover_color = tokens.accent();
        title_row = title_row.child(
            div()
                .id(("dock-favorite", 0usize))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .p_0p5()
                .cursor_pointer()
                .hover(move |style| style.text_color(hover_color).opacity(0.9))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    on_favorite(event, window, cx);
                })
                .child(icon(
                    if fav_active {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    },
                    14.0,
                    fav_color,
                )),
        );
    }

    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_0()
        .child(title_row);
    if !artist.trim().is_empty() {
        text = text.child(
            div()
                .w_full()
                .text_size(px(tokens.type_scale.body_small))
                .line_height(px(15.0))
                .text_color(tokens.fg_variant())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(artist),
        );
    }
    text
}

fn transport_controls(tokens: &M3Tokens, state: &UiState, actions: &DockActions) -> Div {
    let previous = actions.previous.clone();
    let play_pause = actions.play_pause.clone();
    let next = actions.next.clone();

    div()
        .flex()
        .items_center()
        .gap_2()
        .child(attach(
            skip_button(("dock-prev", 0usize), tokens, false),
            previous,
        ))
        .child(play_pause_button(tokens, state.is_playing(), play_pause))
        .child(attach(
            skip_button(("dock-next", 0usize), tokens, true),
            next,
        ))
}

/// Crisp Lucide skip-previous or skip-next button.
fn skip_button(id: impl Into<gpui::ElementId>, tokens: &M3Tokens, next: bool) -> Stateful<Div> {
    let color = tokens.fg();
    let hover_bg = tokens.fg().with_alpha(0.10);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded(px(15.0))
        .bg(tokens.fg().with_alpha(0.05))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .child(icon(
            if next {
                Icon::SkipForward
            } else {
                Icon::SkipBack
            },
            15.0,
            color,
        ))
}

fn play_pause_button(tokens: &M3Tokens, playing: bool, on_click: Handler) -> Stateful<Div> {
    // M3 Expressive morph: circle when paused, rounded squircle when playing (same footprint).
    let radius = if playing { 11.0 } else { PLAY_SIZE / 2.0 };
    div()
        .id("dock-play")
        .flex()
        .items_center()
        .justify_center()
        .size(px(PLAY_SIZE))
        .rounded(px(radius))
        .bg(tokens.accent())
        .cursor_pointer()
        .hover(|style| style.opacity(0.88))
        .on_click(move |event, window, cx| on_click(event, window, cx))
        .child(icon(
            if playing { Icon::Pause } else { Icon::Play },
            16.0,
            tokens.on_accent(),
        ))
}

fn icon_toggle_button(
    id: impl Into<gpui::ElementId>,
    tokens: &M3Tokens,
    active: bool,
    on_click: Handler,
    glyph: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded(px(15.0))
        .bg(if active {
            tokens.accent_container()
        } else {
            tokens.fg().with_alpha(0.05)
        })
        .cursor_pointer()
        .hover(|style| style.opacity(0.85))
        .on_click(move |event, window, cx| on_click(event, window, cx))
        .child(glyph)
}

/// Right column: Lyrics & Queue toggles plus a Lucide speaker icon and volume slider.
fn utility_block(tokens: &M3Tokens, state: &UiState, actions: &DockActions) -> Div {
    let lyrics_active = state.right_panel == crate::state::RightPanel::Lyrics;
    let queue_active = state.right_panel == crate::state::RightPanel::Queue;
    let autoplay_active = state.autoplay;
    let autoplay_color = if autoplay_active {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };
    let lyrics_color = if lyrics_active {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };
    let queue_color = if queue_active {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };
    let volume_icon = if state.volume <= 0.01 {
        Icon::VolumeMute
    } else if state.volume < 0.5 {
        Icon::VolumeLow
    } else {
        Icon::VolumeHigh
    };

    div()
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .child(icon_toggle_button(
            ("dock-autoplay", 0usize),
            tokens,
            autoplay_active,
            actions.toggle_autoplay.clone(),
            icon(Icon::Infinity, 16.0, autoplay_color),
        ))
        .child(icon_toggle_button(
            ("dock-lyrics", 0usize),
            tokens,
            lyrics_active,
            actions.toggle_lyrics.clone(),
            icon(Icon::Lyrics, 16.0, lyrics_color),
        ))
        .child(icon_toggle_button(
            ("dock-queue", 0usize),
            tokens,
            queue_active,
            actions.toggle_queue.clone(),
            icon(Icon::Queue, 16.0, queue_color),
        ))
        .child(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .mx_0p5()
                .bg(tokens.outline_variant()),
        )
        .child(icon(volume_icon, 16.0, tokens.fg_variant()))
        .child(volume_slider(
            tokens,
            "dock-volume",
            state.volume,
            state.dragging_volume,
            actions.volume_start.clone(),
            actions.volume.clone(),
            actions.volume_end.clone(),
        ))
}

fn progress_row(tokens: &M3Tokens, state: &UiState, actions: &DockActions) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2p5()
        .w_full()
        .child(
            div()
                .flex_shrink_0()
                .w(px(34.0))
                .text_size(px(tokens.type_scale.label_small))
                .text_color(tokens.fg_variant())
                .child(state.position_label()),
        )
        .child(
            div().flex_1().min_w_0().child(expressive_seekbar(
                tokens,
                "dock-seek",
                state.seek_fraction(),
                state.buffered_fraction(),
                state.dragging_seek.is_some(),
                actions.seek_preview.clone(),
                actions.seek.clone(),
            )),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(34.0))
                .text_right()
                .text_size(px(tokens.type_scale.label_small))
                .text_color(tokens.fg_variant())
                .child(state.duration_label()),
        )
}
