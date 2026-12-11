//! Album, playlist, and artist detail screen with live-fetched tracklists,
//! Apple Music editorial descriptions, and multi-select bulk actions.

use crate::app::AppleMusicApp;
use crate::components::context_menu::{ContextMenuTarget, SongPlaySource};
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{
    artwork_view, caption, empty_state, filled_pill, outlined_pill, tonal_pill,
};
use crate::data::{CardKind, TrackRow};
use crate::theme::{AlphaExt, M3Tokens};
use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, SharedString, div,
    prelude::*, px, rgba,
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
    let track_meta = if collection.loading {
        "Loading tracks\u{2026}".to_string()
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
    let meta_line = match collection.tagline.as_deref() {
        Some(tag) => format!("{tag} \u{00b7} {track_meta}"),
        None => track_meta,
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

    // Clean, flat Apple Music header (no gradient card, no "Album" pill).
    let mut title_block = div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0()
                .child(
                    div()
                        .text_size(px(tokens.type_scale.headline_large))
                        .line_height(px(34.0))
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
                        .line_height(px(22.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.accent())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(card.subtitle.clone()),
                ),
        )
        .child(
            div()
                .text_size(px(tokens.type_scale.label_small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.fg_variant())
                .child(meta_line),
        );

    if let Some(desc) = collection.description.as_deref() {
        title_block = title_block.child(
            div()
                .pt_0p5()
                .max_w(px(680.0))
                .text_size(px(tokens.type_scale.body_small))
                .line_height(px(19.0))
                .text_color(tokens.fg_variant())
                .child(desc.to_string()),
        );
    }

    let mut action_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2p5()
        .pt_2()
        .child(filled_pill("collection-play", tokens, "\u{25B6}  Play").on_click(play_all))
        .child(
            tonal_pill("collection-shuffle", tokens, "\u{21C4}  Shuffle").on_click(shuffle_all),
        )
        .child(outlined_pill("collection-queue", tokens, "+ Queue").on_click(add_to_queue));

    if card.kind == CardKind::Album {
        action_row = action_row.child(
            div()
                .id("collection-fav")
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.0))
                .rounded(px(18.0))
                .cursor_pointer()
                .hover(|s| s.opacity(0.8))
                .on_click(toggle_fav)
                .child(icon(
                    if is_fav {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    },
                    18.0,
                    if is_fav {
                        tokens.accent()
                    } else {
                        tokens.fg_variant()
                    },
                )),
        );
    }
    if !card.is_library && matches!(card.kind, CardKind::Album | CardKind::Playlist) {
        action_row = action_row
            .child(outlined_pill("collection-add-lib", tokens, "+ Library").on_click(add_to_lib));
    }

    let hero = div()
        .flex()
        .items_end()
        .gap_6()
        .pb_2()
        .child(
            div()
                .flex_shrink_0()
                .rounded(px(tokens.shape.extra_large))
                .shadow_lg()
                .child(artwork_view(
                    &app.artwork,
                    card.artwork.as_deref(),
                    card.seed,
                    216.0,
                    tokens.shape.extra_large,
                    kind_symbol,
                )),
        )
        .child(title_block.child(action_row));

    // Bulk action bar shown when one or more tracks are selected.
    let bulk_bar = if !collection.selected.is_empty() {
        let count = collection.selected.len();
        let bulk_next = cx.listener(|app, _e: &ClickEvent, _w, cx| {
            app.enqueue_selected_collection_tracks(true, cx);
        });
        let bulk_queue = cx.listener(|app, _e: &ClickEvent, _w, cx| {
            app.enqueue_selected_collection_tracks(false, cx);
        });
        let bulk_fav = cx.listener(|app, _e: &ClickEvent, _w, cx| {
            app.favorite_selected_collection_tracks(cx);
        });
        let bulk_pl = cx.listener(|app, _e: &ClickEvent, window, cx| {
            app.create_playlist_from_selection(window, cx);
        });
        let bulk_clear = cx.listener(|app, _e: &ClickEvent, _w, cx| {
            app.clear_collection_selection(cx);
        });
        let hover = tokens.fg().with_alpha(0.08);
        let pill = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded(px(tokens.shape.full))
                .bg(tokens.surface_high())
                .text_size(px(tokens.type_scale.label_medium))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg())
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(label)
        };
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .py_2()
                .rounded(px(tokens.shape.large))
                .bg(tokens.accent_container().with_alpha(0.45))
                .border_1()
                .border_color(tokens.accent().with_alpha(0.35))
                .child(
                    div()
                        .text_size(px(tokens.type_scale.label_large))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.fg())
                        .child(format!(
                            "{count} track{} selected",
                            if count == 1 { "" } else { "s" }
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(pill("bulk-play-next", "Play Next").on_click(bulk_next))
                        .child(pill("bulk-add-queue", "Add to Queue").on_click(bulk_queue))
                        .child(pill("bulk-favorite", "Favorite").on_click(bulk_fav))
                        .child(pill("bulk-playlist", "+ New Playlist").on_click(bulk_pl))
                        .child(pill("bulk-clear", "Clear").on_click(bulk_clear)),
                ),
        )
    } else {
        None
    };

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
        let mut list = div().flex().flex_col().gap_0p5().w_full();
        for (index, song) in collection.tracks.iter().enumerate() {
            let row = TrackRow::from_song(song);
            let selected = collection.selected.contains(&index);
            let track_num = song
                .attributes
                .track_number
                .map(|n| n.to_string())
                .unwrap_or_else(|| (index + 1).to_string());
            let group_name: SharedString = format!("col-row-grp-{index}").into();
            let hover_bg = if selected {
                tokens.accent_container().with_alpha(0.55)
            } else {
                tokens.fg().with_alpha(0.06)
            };
            let row_bg = if selected {
                tokens.accent_container().with_alpha(0.42)
            } else {
                tokens.fg().with_alpha(0.0)
            };

            let on_row_click = cx.listener(
                move |app: &mut AppleMusicApp, event: &ClickEvent, _window, cx| {
                    if event.click_count() >= 2 {
                        app.play_active_collection(index, false, cx);
                    } else {
                        let mods = event.modifiers();
                        app.select_collection_track(
                            index,
                            mods.control || mods.platform,
                            mods.shift,
                            cx,
                        );
                    }
                },
            );
            let on_cover_play = cx.listener(
                move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    app.play_active_collection(index, false, cx);
                },
            );
            let song_for_ctx = song.clone();
            let on_ctx = cx.listener(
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

            // Cover with hover-darkened scrim + one-click play icon.
            let cover = div()
                .id(("col-cover-play", index))
                .relative()
                .flex_shrink_0()
                .size(px(42.0))
                .rounded(px(tokens.shape.small))
                .overflow_hidden()
                .cursor_pointer()
                .on_click(on_cover_play)
                .child(artwork_view(
                    &app.artwork,
                    row.artwork.as_deref(),
                    row.seed,
                    42.0,
                    tokens.shape.small,
                    "\u{266B}",
                ))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x0000_0088))
                        .opacity(0.0)
                        .group_hover(group_name.clone(), |style| style.opacity(1.0))
                        .child(icon(Icon::Play, 16.0, gpui::white())),
                );

            let row_el = div()
                .id(("collection-track", index))
                .group(group_name)
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_1p5()
                .w_full()
                .min_w_0()
                .rounded(px(tokens.shape.medium))
                .bg(row_bg)
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .on_click(on_row_click)
                .on_mouse_down(MouseButton::Right, on_ctx)
                .child(
                    div()
                        .w(px(24.0))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(px(tokens.type_scale.label_medium))
                        .text_color(if selected {
                            tokens.accent()
                        } else {
                            tokens.fg_variant()
                        })
                        .child(track_num),
                )
                .child(cover)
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
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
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
                                .child(row.artist.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(tokens.type_scale.label_medium))
                        .text_color(tokens.fg_variant())
                        .child(row.duration_label()),
                );

            list = list.child(row_el);
        }
        list
    };

    let mut page = div()
        .id("collection")
        .flex()
        .flex_col()
        .gap_4()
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
        .child(hero);

    if let Some(bar) = bulk_bar {
        page = page.child(bar);
    }

    page.child(body)
}

/// Unused helper kept for potential callers; caption is imported for consistency.
#[allow(dead_code)]
fn _keep_caption(tokens: &M3Tokens, text: &str) -> Div {
    caption(tokens, text)
}
