//! Album, playlist, and artist detail screen with live-fetched tracklists.

use crate::app::AppleMusicApp;
use crate::components::context_menu::{ContextMenuTarget, SongPlaySource};
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{
    artwork_view, caption, chip, empty_state, filled_pill, outlined_pill, tonal_pill, track_button,
};
use crate::data::{CardKind, TrackRow};
use crate::theme::{AlphaExt, M3Tokens};
use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};

/// Render the active Album / Playlist / Artist detail screen.
pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let back = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.close_collection(cx),
    );

    let Some(collection) = app.active_collection.as_ref() else {
        return div()
            .id("collection-empty")
            .flex()
            .flex_col()
            .gap_5()
            .p_6()
            .h_full()
            .child(
                div()
                    .flex()
                    .child(outlined_pill("collection-back", tokens, "\u{2190} Back").on_click(back)),
            )
            .child(empty_state(
                tokens,
                "Nothing selected",
                "Pick an album, playlist, or artist to view its tracks.",
            ));
    };

    let card = &collection.card;
    let total_ms: u64 = collection
        .tracks
        .iter()
        .filter_map(|song| song.attributes.duration_in_millis)
        .sum();
    let meta = if collection.loading {
        "Loading tracks from Apple Music\u{2026}".to_string()
    } else if collection.tracks.is_empty() {
        "No tracks available".to_string()
    } else {
        let mins = total_ms / 60_000;
        let count = collection.tracks.len();
        let noun = if count == 1 { "track" } else { "tracks" };
        if mins > 0 {
            format!("{count} {noun} \u{00b7} {mins} min")
        } else {
            format!("{count} {noun}")
        }
    };

    let play_all = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.play_active_collection(0, false, cx);
        },
    );
    let shuffle_all = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.play_active_collection(0, true, cx);
        },
    );
    let card_for_queue = card.clone();
    let add_to_queue = cx.listener(
        move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.enqueue_collection(card_for_queue.clone(), false, cx);
        },
    );
    let is_fav = app.is_favorite(&card.id);
    let card_for_fav = card.clone();
    let toggle_fav = cx.listener(
        move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.toggle_album_favorite(&card_for_fav, cx);
        },
    );
    let card_for_lib = card.clone();
    let add_to_lib = cx.listener(
        move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.add_collection_to_library(&card_for_lib, cx);
        },
    );

    let kind_symbol = match card.kind {
        CardKind::Album => "\u{25A6}",
        CardKind::Playlist => "\u{2261}",
        CardKind::Artist => "\u{25CF}",
    };
    let top = tokens.theme.surface_container_low.mix(card.seed, 0.16);
    let bottom = tokens.theme.surface_container_high;

    let hero = div()
        .flex()
        .items_center()
        .gap_6()
        .p_6()
        .rounded(px(tokens.shape.extra_extra_large))
        .bg(linear_gradient(
            125.0,
            linear_color_stop(top.hsla(), 0.0),
            linear_color_stop(bottom.hsla(), 1.0),
        ))
        .border_1()
        .border_color(tokens.outline_variant().with_alpha(0.55))
        .child(
            div()
                .flex_shrink_0()
                .rounded(px(tokens.shape.extra_large))
                .border_1()
                .border_color(tokens.outline_variant().with_alpha(0.45))
                .shadow_lg()
                .child(artwork_view(
                    &app.artwork,
                    card.artwork.as_deref(),
                    card.seed,
                    200.0,
                    tokens.shape.extra_large,
                    kind_symbol,
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .flex_1()
                .min_w_0()
                .child(div().flex().child(chip(tokens, card.kind.label())))
                .child(
                    div()
                        .text_size(px(tokens.type_scale.headline_large))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tokens.fg())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(card.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(tokens.type_scale.title_medium))
                        .text_color(tokens.fg_variant())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(card.subtitle.clone()),
                )
                .child(caption(tokens, meta))
                .child({
                    let mut action_row = div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_3()
                        .pt_1()
                        .child(
                            filled_pill("collection-play", tokens, "\u{25B6}  Play")
                                .on_click(play_all),
                        )
                        .child(
                            tonal_pill("collection-shuffle", tokens, "\u{21C4}  Shuffle")
                                .on_click(shuffle_all),
                        )
                        .child(
                            outlined_pill("collection-queue", tokens, "+ Queue")
                                .on_click(add_to_queue),
                        );

                    if card.kind == CardKind::Album {
                        action_row = action_row.child(
                            div()
                                .id("collection-fav")
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(38.0))
                                .rounded(px(19.0))
                                .border_1()
                                .border_color(if is_fav {
                                    tokens.accent()
                                } else {
                                    tokens.outline()
                                })
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.85))
                                .on_click(toggle_fav)
                                .child(icon(
                                    if is_fav {
                                        Icon::HeartFilled
                                    } else {
                                        Icon::Heart
                                    },
                                    16.0,
                                    if is_fav {
                                        tokens.accent()
                                    } else {
                                        tokens.fg()
                                    },
                                )),
                        );
                    }
                    if !card.is_library
                        && matches!(card.kind, CardKind::Album | CardKind::Playlist)
                    {
                        action_row = action_row.child(
                            outlined_pill("collection-add-lib", tokens, "+ Library")
                                .on_click(add_to_lib),
                        );
                    }
                    action_row
                }),
        );

    let body: Div = if collection.loading {
        empty_state(
            tokens,
            "Loading tracks\u{2026}",
            "Fetching the tracklist from Apple Music.",
        )
    } else if let Some(err) = collection.error.as_deref() {
        empty_state(tokens, "Could not load tracks", err)
    } else if collection.tracks.is_empty() {
        empty_state(
            tokens,
            "No tracks found",
            "Apple Music did not return any playable tracks for this item.",
        )
    } else {
        let mut list = div().flex().flex_col().gap_1().w_full();
        for (index, song) in collection.tracks.iter().enumerate() {
            let row = TrackRow::from_song(song);
            let track_num = song
                .attributes
                .track_number
                .map(|n| n.to_string())
                .unwrap_or_else(|| (index + 1).to_string());
            let play = cx.listener(
                move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
                    app.play_active_collection(index, false, cx);
                },
            );
            let song_for_ctx = song.clone();
            let ctx = cx.listener(
                move |app: &mut AppleMusicApp, event: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    app.open_context_menu(
                        ContextMenuTarget::Song {
                            song: song_for_ctx.clone(),
                            source: SongPlaySource::CollectionTrack(index),
                        },
                        event.position,
                        cx,
                    );
                },
            );
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .w(px(28.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_size(px(tokens.type_scale.label_medium))
                            .text_color(tokens.fg_variant())
                            .child(track_num),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            track_button(tokens, &app.artwork, &row, "collection-track", index)
                                .on_click(play)
                                .on_mouse_down(MouseButton::Right, ctx),
                        ),
                    ),
            );
        }
        list
    };

    div()
        .id("collection")
        .flex()
        .flex_col()
        .gap_5()
        .p_6()
        .pb(px(116.0))
        .h_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .items_center()
                .child(outlined_pill("collection-back", tokens, "\u{2190} Back").on_click(back)),
        )
        .child(hero)
        .child(body)
}
