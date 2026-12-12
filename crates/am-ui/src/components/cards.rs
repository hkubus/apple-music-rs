//! Album / playlist / artist cards and the responsive full-width grid.

use crate::components::icons::{Icon, icon};
use crate::components::widgets::artwork_view;
use crate::data::{CardKind, MediaCard};
use crate::runtime::ArtworkMap;
use crate::theme::M3Tokens;
use gpui::{
    App, Div, FontWeight, MouseButton, Pixels, Point, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use std::rc::Rc;

/// Callback invoked with the index of the clicked card.
pub type CardOpen = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// Callback invoked when a card is right-clicked (index + cursor position).
pub type CardContextMenu = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App)>;

/// Spacing between grid cards in pixels (`gap_3`).
const GRID_GAP: f32 = 12.0;
/// Preferred minimum card width before adding another column.
const MIN_CARD_WIDTH: f32 = 148.0;

fn kind_symbol(kind: CardKind) -> &'static str {
    match kind {
        CardKind::Album => "\u{25A6}",
        CardKind::Playlist => "\u{2261}",
        CardKind::Artist => "\u{25CF}",
    }
}

/// One album/playlist/artist card with expressive rounding, hover elevation,
/// and a hover-revealed play FAB in the bottom-right corner of the artwork.
///
/// `prefix` scopes the element id, so the several grids a screen can stack (Home
/// feed vs. Home rotation, Library, Search) never collide on duplicate ids.
#[allow(clippy::too_many_arguments)]
pub fn media_card(
    tokens: &M3Tokens,
    artwork: &ArtworkMap,
    card: &MediaCard,
    prefix: &'static str,
    index: usize,
    width: f32,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    on_play: impl Fn(&mut Window, &mut App) + 'static,
    on_context_menu: Option<impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static>,
) -> Stateful<Div> {
    let art = (width - 20.0).max(88.0);
    let radius = tokens.shape.artwork_corner(art);
    let hover = tokens.surface_high();
    let group_name: SharedString = format!("{prefix}-grp-{index}").into();
    let play_id: SharedString = format!("{prefix}-play-{index}").into();

    let play_fab = div()
        .id(play_id)
        .absolute()
        .bottom_2()
        .right_2()
        .flex()
        .items_center()
        .justify_center()
        .size(px(36.0))
        .rounded(px(18.0))
        .bg(tokens.accent())
        .shadow_lg()
        .cursor_pointer()
        .opacity(0.0)
        .group_hover(group_name.clone(), |style| style.opacity(1.0))
        .hover(|style| style.opacity(0.92))
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            on_play(window, cx);
        })
        .child(icon(Icon::Play, 15.0, tokens.on_accent()));

    let mut card_el = div()
        .id((prefix, index))
        .group(group_name)
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap_2()
        .p_2p5()
        .w(px(width))
        .min_w_0()
        .overflow_hidden()
        .rounded(px(tokens.shape.large))
        .bg(tokens.surface_low())
        .border_1()
        .border_color(tokens.outline_variant())
        .cursor_pointer()
        .hover(move |style| style.bg(hover).shadow_lg())
        .on_click(move |_event, window, cx| on_click(window, cx));

    if let Some(on_ctx) = on_context_menu {
        card_el = card_el.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            on_ctx(event.position, window, cx);
        });
    }

    card_el
        .child(
            div()
                .relative()
                .flex_shrink_0()
                .w(px(art))
                .h(px(art))
                .mx_auto()
                .child(artwork_view(
                    artwork,
                    card.artwork.as_deref(),
                    card.seed,
                    art,
                    radius,
                    kind_symbol(card.kind),
                ))
                .child(play_fab),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_0()
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .w_full()
                        .text_size(px(tokens.type_scale.body_medium))
                        .line_height(px(19.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.fg())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(card.title.clone()),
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
                        .child(card.subtitle.clone()),
                ),
        )
}

/// Responsive full-width card grid shared by Home and Search.
///
/// Uses explicit `flex_shrink_0` rows of exact `card_width` tiles so cards
/// fill 100% of `available_width` cleanly and never squish vertically inside a
/// scrollable flex column.
#[allow(clippy::too_many_arguments)]
pub fn card_grid(
    tokens: &M3Tokens,
    artwork: &ArtworkMap,
    cards: &[MediaCard],
    prefix: &'static str,
    available_width: f32,
    on_open: CardOpen,
    on_play: CardOpen,
    on_context_menu: Option<CardContextMenu>,
) -> Div {
    let (cols, card_width) = grid_geometry(available_width);

    let mut container = div().flex().flex_col().flex_shrink_0().gap_3().w_full();
    for (row_idx, chunk) in cards.chunks(cols).enumerate() {
        let mut row = div().flex().flex_row().flex_shrink_0().gap_3().w_full();
        for (col_idx, card) in chunk.iter().enumerate() {
            let index = row_idx * cols + col_idx;
            let on_open = on_open.clone();
            let on_play = on_play.clone();
            let ctx_cb = on_context_menu.clone().map(|cb| {
                move |pos: Point<Pixels>, window: &mut Window, cx: &mut App| {
                    cb(index, pos, window, cx)
                }
            });
            row = row.child(media_card(
                tokens,
                artwork,
                card,
                prefix,
                index,
                card_width,
                move |window, cx| on_open(index, window, cx),
                move |window, cx| on_play(index, window, cx),
                ctx_cb,
            ));
        }
        container = container.child(row);
    }
    container
}

/// Compute `(columns, card_width)` for a given container width.
pub fn grid_geometry(available_width: f32) -> (usize, f32) {
    let width = available_width.max(320.0);
    let cols = ((width + GRID_GAP) / (MIN_CARD_WIDTH + GRID_GAP))
        .floor()
        .clamp(2.0, 10.0) as usize;
    let card_width = ((width - GRID_GAP * (cols as f32 - 1.0)) / cols as f32).floor();
    (cols, card_width)
}

/// Virtualized full-width card grid backed by `gpui::uniform_list`.
///
/// Only the visible rows are built and have their artwork decoded/uploaded to
/// the GPU texture atlas, keeping RAM and VRAM flat regardless of library size.
#[allow(clippy::too_many_arguments)]
pub fn virtual_card_grid(
    tokens: M3Tokens,
    artwork: ArtworkMap,
    cards: Vec<MediaCard>,
    prefix: &'static str,
    available_width: f32,
    on_open: CardOpen,
    on_play: CardOpen,
    on_context_menu: Option<CardContextMenu>,
) -> gpui::UniformList {
    let (cols, card_width) = grid_geometry(available_width);
    let row_count = cards.len().div_ceil(cols);

    gpui::uniform_list(SharedString::from(format!("{prefix}-vgrid")), row_count, move |range, _window, _cx| {
        range
            .map(|row_idx| {
                let start = row_idx * cols;
                let end = (start + cols).min(cards.len());
                let mut row = div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .gap_3()
                    .pb_3()
                    .w_full();
                for (offset, card) in cards[start..end].iter().enumerate() {
                    let index = start + offset;
                    let on_open = on_open.clone();
                    let on_play = on_play.clone();
                    let ctx_cb = on_context_menu.clone().map(|cb| {
                        move |pos: Point<Pixels>, window: &mut Window, cx: &mut App| {
                            cb(index, pos, window, cx)
                        }
                    });
                    row = row.child(media_card(
                        &tokens,
                        &artwork,
                        card,
                        prefix,
                        index,
                        card_width,
                        move |window, cx| on_open(index, window, cx),
                        move |window, cx| on_play(index, window, cx),
                        ctx_cb,
                    ));
                }
                row
            })
            .collect()
    })
}
