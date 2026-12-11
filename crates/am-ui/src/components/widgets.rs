//! Shared Material 3 Expressive visual primitives.
//!
//! These are deliberately dumb builders: they take tokens and data and return
//! elements. Interaction listeners are attached by the app/views layer, which is
//! the only place that owns the `Context<AppleMusicApp>`.

use crate::components::icons::{Icon, icon};
use crate::data::TrackRow;
use crate::runtime::ArtworkMap;
use crate::theme::AlphaExt;
use crate::theme::{M3Tokens, Rgb8};
use gpui::{
    AnyElement, Div, ElementId, FontWeight, ObjectFit, Stateful, div, img, linear_color_stop,
    linear_gradient, prelude::*, px,
};

/// Width of the expressive navigation rail.
pub const RAIL_WIDTH: f32 = 108.0;
/// Height of the floating now-playing dock.
pub const DOCK_HEIGHT: f32 = 116.0;
/// Preferred width of a media card tile (grids wrap around this).
pub const CARD_WIDTH: f32 = 176.0;

/// A centered glyph in a themed color.
pub fn glyph(symbol: &str, size: f32, color: gpui::Hsla) -> Div {
    div()
        .text_size(px(size))
        .text_color(color)
        .child(symbol.to_string())
        .text_center()
}

/// Expressive headline text.
pub fn headline(tokens: &M3Tokens, text: impl Into<String>, size: f32) -> Div {
    div()
        .text_size(px(size))
        .font_weight(FontWeight::BOLD)
        .text_color(tokens.fg())
        .child(text.into())
}

/// Secondary supporting text.
pub fn caption(tokens: &M3Tokens, text: impl Into<String>) -> Div {
    div()
        .text_size(px(tokens.type_scale.body_small))
        .text_color(tokens.fg_variant())
        .child(text.into())
}

/// Section header with an optional supporting line.
pub fn section_header(tokens: &M3Tokens, title: impl Into<String>, subtitle: Option<&str>) -> Div {
    let mut header = div().flex().flex_col().gap_1().child(headline(
        tokens,
        title,
        tokens.type_scale.headline_small,
    ));
    if let Some(subtitle) = subtitle {
        header = header.child(caption(tokens, subtitle));
    }
    header
}

/// A filled pill button (primary action).
pub fn filled_pill(id: impl Into<ElementId>, tokens: &M3Tokens, label: &str) -> Stateful<Div> {
    div()
        .id(id)
        .px_5()
        .py_2()
        .rounded(px(tokens.shape.full))
        .bg(tokens.accent())
        .text_color(tokens.on_accent())
        .text_size(px(tokens.type_scale.label_large))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|style| style.opacity(0.88))
        .child(label.to_string())
}

/// A tonal pill button (secondary action).
pub fn tonal_pill(id: impl Into<ElementId>, tokens: &M3Tokens, label: &str) -> Stateful<Div> {
    div()
        .id(id)
        .px_5()
        .py_2()
        .rounded(px(tokens.shape.full))
        .bg(tokens.accent_container())
        .text_color(tokens.on_accent_container())
        .text_size(px(tokens.type_scale.label_large))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|style| style.opacity(0.88))
        .child(label.to_string())
}

/// Circular icon button with a Lucide refresh icon.
pub fn refresh_icon_button(id: impl Into<ElementId>, tokens: &M3Tokens) -> Stateful<Div> {
    let color = tokens.fg_variant();
    let hover_bg = tokens.fg().with_alpha(0.08);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(34.0))
        .rounded(px(17.0))
        .bg(tokens.surface_low())
        .border_1()
        .border_color(tokens.outline_variant().with_alpha(0.6))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .child(icon(Icon::RefreshCw, 16.0, color))
}

/// An outlined pill button (quiet action).
pub fn outlined_pill(id: impl Into<ElementId>, tokens: &M3Tokens, label: &str) -> Stateful<Div> {
    let hover_bg = tokens.fg().with_alpha(0.06);
    div()
        .id(id)
        .px_5()
        .py_2()
        .rounded(px(tokens.shape.full))
        .border_1()
        .border_color(tokens.outline())
        .text_color(tokens.fg())
        .text_size(px(tokens.type_scale.label_large))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .child(label.to_string())
}

/// A segmented pill tab; the selected segment gets a primary-container fill.
pub fn segmented_pill(
    id: impl Into<ElementId>,
    tokens: &M3Tokens,
    label: &str,
    selected: bool,
) -> Stateful<Div> {
    let hover_bg = tokens.fg().with_alpha(0.08);
    div()
        .id(id)
        .px_4()
        .py_1p5()
        .rounded(px(tokens.shape.full))
        .bg(if selected {
            tokens.accent_container()
        } else {
            tokens.fg().with_alpha(0.0)
        })
        .text_color(if selected {
            tokens.on_accent_container()
        } else {
            tokens.fg_variant()
        })
        .text_size(px(tokens.type_scale.label_large))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .child(label.to_string())
}

/// A circular icon button used for skip / play controls.
pub fn circle_button(
    id: impl Into<ElementId>,
    tokens: &M3Tokens,
    symbol: &str,
    size: f32,
    filled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size / 2.0))
        .bg(if filled {
            tokens.accent()
        } else {
            tokens.fg().with_alpha(0.06)
        })
        .cursor_pointer()
        .hover(move |style| style.opacity(0.85))
        .child(glyph(
            symbol,
            size * 0.45,
            if filled {
                tokens.on_accent()
            } else {
                tokens.fg()
            },
        ))
}

/// Small square artwork placeholder: an expressive gradient squircle with a glyph.
pub fn artwork_tile(seed: Rgb8, size: f32, radius: f32, symbol: &str) -> Div {
    let top = seed.lighten(0.28);
    let bottom = seed.darken(0.32);
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(radius))
        .bg(linear_gradient(
            145.0,
            linear_color_stop(top.hsla(), 0.0),
            linear_color_stop(bottom.hsla(), 1.0),
        ))
        .child(
            div()
                .text_size(px(size * 0.32))
                .text_color(seed.lighten(0.9).hsla())
                .child(symbol.to_string()),
        )
}

/// Real artwork when the thumbnail is already on disk, the tonal gradient otherwise.
///
/// This is the one place that bridges the async artwork cache to rendering, so
/// every screen degrades identically while a download is pending or offline.
pub fn artwork_view(
    artwork: &ArtworkMap,
    url: Option<&str>,
    seed: Rgb8,
    size: f32,
    radius: f32,
    symbol: &str,
) -> AnyElement {
    match url.and_then(|url| artwork.path(url)) {
        Some(path) => img(path)
            .size(px(size))
            .rounded(px(radius))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => artwork_tile(seed, size, radius, symbol).into_any_element(),
    }
}

/// Two crisp rounded bars for pause, a filled triangle for play.
///
/// Shared by the dock and the Now Playing screen so neither falls back to an
/// `"II"` text placeholder.
pub fn transport_icon(color: gpui::Hsla, playing: bool, size: f32) -> AnyElement {
    if playing {
        div()
            .flex()
            .items_center()
            .gap(px(size * 0.34))
            .child(
                div()
                    .w(px(size * 0.26))
                    .h(px(size * 0.86))
                    .rounded(px(size * 0.13))
                    .bg(color),
            )
            .child(
                div()
                    .w(px(size * 0.26))
                    .h(px(size * 0.86))
                    .rounded(px(size * 0.13))
                    .bg(color),
            )
            .into_any_element()
    } else {
        div()
            .text_size(px(size))
            .text_color(color)
            .child("\u{25B6}")
            .into_any_element()
    }
}

/// Thin tonal separator.
pub fn divider(tokens: &M3Tokens) -> Div {
    div()
        .h(px(1.0))
        .w_full()
        .bg(tokens.outline_variant().with_alpha(0.6))
}

/// Placeholder block shown when a collection has no entries.
pub fn empty_state(tokens: &M3Tokens, title: &str, body: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_10()
        .rounded(px(tokens.shape.extra_large))
        .bg(tokens.surface_low())
        .child(headline(tokens, title, tokens.type_scale.title_large))
        .child(caption(tokens, body))
}

/// A single track row: real artwork thumbnail, title, artist · album, duration.
///
/// Every text line is clipped to one line with an ellipsis, so a long title can
/// never bleed out of the row or push the duration column around.
pub fn track_row(tokens: &M3Tokens, artwork: &ArtworkMap, row: &TrackRow, radius: f32) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(px(radius))
        .w_full()
        .child(div().flex_shrink_0().child(artwork_view(
            artwork,
            row.artwork.as_deref(),
            row.seed,
            42.0,
            tokens.shape.small,
            "\u{266B}",
        )))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_0()
                .child(
                    div()
                        .w_full()
                        .text_size(px(tokens.type_scale.body_large))
                        .line_height(px(20.0))
                        .text_color(tokens.fg())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(row.title.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(tokens.type_scale.body_small))
                        .line_height(px(16.0))
                        .text_color(tokens.fg_variant())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(format!("{} \u{00b7} {}", row.artist, row.album)),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(tokens.type_scale.label_medium))
                .text_color(tokens.fg_variant())
                .child(row.duration_label()),
        )
}

/// A tonal status chip (`10 songs`, `Cached`, ...).
pub fn chip(tokens: &M3Tokens, label: impl Into<String>) -> Div {
    div()
        .px_3()
        .py_1()
        .rounded(px(tokens.shape.full))
        .bg(tokens.surface_highest())
        .text_size(px(tokens.type_scale.label_small))
        .text_color(tokens.fg_variant())
        .child(label.into())
}

/// A track row wrapped in an interactive, hoverable surface.
pub fn track_button(
    tokens: &M3Tokens,
    artwork: &ArtworkMap,
    row: &TrackRow,
    prefix: &'static str,
    index: usize,
) -> Stateful<Div> {
    let hover = tokens.fg().with_alpha(0.08);
    let stripe = if index % 2 == 1 {
        tokens.fg().with_alpha(0.03)
    } else {
        tokens.fg().with_alpha(0.0)
    };
    div()
        .id((prefix, index))
        .w_full()
        .min_w_0()
        .cursor_pointer()
        .rounded(px(tokens.shape.medium))
        .bg(stripe)
        .hover(move |style| style.bg(hover))
        .child(track_row(tokens, artwork, row, tokens.shape.medium))
}
