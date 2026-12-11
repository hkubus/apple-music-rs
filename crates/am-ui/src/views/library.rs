//! Library screen: compact Material 3 Expressive connected segmented selector
//! over the local SQLite cache.

use crate::app::AppleMusicApp;
use crate::components::cards::{CardContextMenu, CardOpen, virtual_card_grid};
use crate::components::context_menu::{ContextMenuTarget, SongPlaySource};
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{empty_state, refresh_icon_button, track_button};
use crate::state::LibraryTab;
use crate::theme::{AlphaExt, M3Tokens};
use gpui::{ClickEvent, Context, FontWeight, MouseButton, div, prelude::*, px, uniform_list};
use std::rc::Rc;

pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let tab = app.state.library_tab;
    let sync = cx
        .listener(|app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.sync_library(cx));

    let all_tabs = LibraryTab::ALL;
    let last_idx = all_tabs.len().saturating_sub(1);
    let hover = tokens.fg().with_alpha(0.08);

    // Material 3 Expressive Connected Button Group (Small, 40dp):
    // - 2px gap between segments, no outline borders
    // - outer ends full-round (20px), inner corners 8px
    // - selected segment morphs all corners to full pill (20px) with primary fill
    // - unselected segments use surface_container_high fill
    let mut segmented_group = div().flex().items_center().gap(px(2.0));
    for (index, segment) in all_tabs.into_iter().enumerate() {
        let selected = segment == tab;
        let count = match segment {
            LibraryTab::Albums => app.library.albums.len(),
            LibraryTab::Songs => app.library.songs.len(),
            LibraryTab::Artists => app.library.artists.len(),
            LibraryTab::Playlists => app.library.playlists.len(),
        };
        let select = cx.listener(
            move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                app.select_library_tab(segment, cx)
            },
        );

        let left_r = if selected || index == 0 { 20.0 } else { 8.0 };
        let right_r = if selected || index == last_idx {
            20.0
        } else {
            8.0
        };
        let bg = if selected {
            tokens.accent()
        } else {
            tokens.surface_high()
        };
        let fg = if selected {
            tokens.on_accent()
        } else {
            tokens.fg_variant()
        };
        let count_fg = if selected {
            tokens.on_accent().with_alpha(0.82)
        } else {
            tokens.fg_variant().with_alpha(0.75)
        };
        let count_bg = if selected {
            tokens.on_accent().with_alpha(0.16)
        } else {
            tokens.fg().with_alpha(0.07)
        };

        let mut btn = div()
            .id(("library-tab", index))
            .flex()
            .items_center()
            .gap_2()
            .h(px(40.0))
            .px_4()
            .rounded_tl(px(left_r))
            .rounded_bl(px(left_r))
            .rounded_tr(px(right_r))
            .rounded_br(px(right_r))
            .bg(bg)
            .cursor_pointer()
            .on_click(select)
            .child(
                div()
                    .text_size(px(tokens.type_scale.label_large))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(fg)
                    .child(segment.label()),
            )
            .child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(tokens.shape.full))
                    .bg(count_bg)
                    .text_size(px(tokens.type_scale.label_small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(count_fg)
                    .child(count.to_string()),
            );

        if !selected {
            btn = btn.hover(move |style| style.bg(hover));
        }

        segmented_group = segmented_group.child(btn);
    }

    let random_album = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.play_random_album(cx),
    );
    let new_playlist = cx.listener(|app: &mut AppleMusicApp, _event: &ClickEvent, window, cx| {
        app.open_create_playlist_modal(Vec::new(), None, window, cx);
    });

    let mut actions = div().flex().items_center().gap_2();

    if tab == LibraryTab::Playlists {
        actions = actions.child(
            div()
                .id("library-new-playlist")
                .flex()
                .items_center()
                .gap_1p5()
                .h(px(36.0))
                .px_3p5()
                .rounded(px(tokens.shape.full))
                .bg(tokens.accent())
                .text_color(tokens.on_accent())
                .text_size(px(tokens.type_scale.label_large))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|style| style.opacity(0.88))
                .on_click(new_playlist)
                .child(icon(Icon::Plus, 15.0, tokens.on_accent()))
                .child("New Playlist"),
        );
    }

    actions = actions
        .child(
            div()
                .id("library-random-album")
                .flex()
                .items_center()
                .gap_1p5()
                .h(px(36.0))
                .px_3p5()
                .rounded(px(tokens.shape.full))
                .bg(tokens.accent_container())
                .text_color(tokens.on_accent_container())
                .text_size(px(tokens.type_scale.label_large))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|style| style.opacity(0.88))
                .on_click(random_album)
                .child(icon(Icon::Dices, 15.0, tokens.on_accent_container()))
                .child("Random Album"),
        )
        .child(refresh_icon_button("library-sync", tokens).on_click(sync));

    let toolbar = div()
        .flex()
        .items_center()
        .justify_between()
        .flex_shrink_0()
        .gap_4()
        .child(segmented_group)
        .child(actions);

    let body = match tab {
        LibraryTab::Songs => songs_body(app, tokens, cx).into_any_element(),
        _ => {
            let cards = app.library.cards(tab, usize::MAX);
            if cards.is_empty() {
                empty_state(
                    tokens,
                    "Nothing here yet",
                    "Press the refresh button to pull your Apple Music library into the local cache.",
                )
                .into_any_element()
            } else {
                let open: CardOpen = Rc::new(cx.processor(
                    move |app: &mut AppleMusicApp, index: usize, _window, cx| {
                        let cards = app.library.cards(tab, usize::MAX);
                        if let Some(card) = cards.get(index).cloned() {
                            app.play_collection(&card, cx);
                        }
                    },
                ));
                let quick_play: CardOpen = Rc::new(cx.processor(
                    move |app: &mut AppleMusicApp, index: usize, _window, cx| {
                        let cards = app.library.cards(tab, usize::MAX);
                        if let Some(card) = cards.get(index).cloned() {
                            app.quick_play_collection(card, cx);
                        }
                    },
                ));
                let ctx_proc = cx.processor(
                    move |app: &mut AppleMusicApp,
                          (index, pos): (usize, gpui::Point<gpui::Pixels>),
                          _window,
                          cx| {
                        let cards = app.library.cards(tab, usize::MAX);
                        if let Some(card) = cards.get(index).cloned() {
                            app.open_context_menu(ContextMenuTarget::Collection { card }, pos, cx);
                        }
                    },
                );
                let ctx_cb: CardContextMenu = Rc::new(move |index, pos, window, cx| {
                    ctx_proc((index, pos), window, cx);
                });
                virtual_card_grid(
                    *tokens,
                    app.artwork.clone(),
                    cards,
                    "library-card",
                    app.content_width,
                    open,
                    quick_play,
                    Some(ctx_cb),
                )
                .flex_1()
                .min_h_0()
                .w_full()
                .pb(px(116.0))
                .into_any_element()
            }
        }
    };

    div()
        .id("library")
        .flex()
        .flex_col()
        .gap_4()
        .px_6()
        .pt_5()
        .h_full()
        .w_full()
        .child(toolbar)
        .child(body)
}

fn songs_body(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let rows = app.library.track_rows(usize::MAX);
    if rows.is_empty() {
        return empty_state(
            tokens,
            "No cached songs",
            "Press the refresh button to pull your Apple Music library into the local cache.",
        )
        .into_any_element();
    }

    let play_song: CardOpen = Rc::new(cx.processor(
        |app: &mut AppleMusicApp, index: usize, _window, cx| {
            app.play_library_song(index, cx);
        },
    ));
    let song_ctx: Rc<dyn Fn(usize, gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::App)> = {
        let proc = cx.processor(
            |app: &mut AppleMusicApp,
             (index, pos): (usize, gpui::Point<gpui::Pixels>),
             _window,
             cx| {
                if let Some(song) = app.library.songs.get(index).cloned() {
                    app.open_context_menu(
                        ContextMenuTarget::Song {
                            song,
                            source: SongPlaySource::LibrarySong(index),
                        },
                        pos,
                        cx,
                    );
                }
            },
        );
        Rc::new(move |index, pos, window, cx| proc((index, pos), window, cx))
    };
    let tokens = *tokens;
    let artwork = app.artwork.clone();
    let count = rows.len();

    uniform_list("library-songs-vlist", count, move |range, _window, _cx| {
        range
            .map(|index| {
                let row = &rows[index];
                let play = play_song.clone();
                let ctx = song_ctx.clone();
                div().pb_1().w_full().child(
                    track_button(&tokens, &artwork, row, "library-track", index)
                        .on_click(move |_event, window, cx| play(index, window, cx))
                        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            cx.stop_propagation();
                            ctx(index, event.position, window, cx);
                        }),
                )
            })
            .collect()
    })
    .flex_1()
    .min_h_0()
    .w_full()
    .pb(px(116.0))
    .into_any_element()
}
