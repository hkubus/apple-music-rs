//! Search results view: grouped Apple Music catalog & local cache results
//! driven by the top-bar search field.

use crate::app::AppleMusicApp;
use crate::components::cards::{CardContextMenu, CardOpen, card_grid};
use crate::components::context_menu::{ContextMenuTarget, SongPlaySource};
use crate::components::widgets::{
    caption, chip, empty_state, headline, section_header, track_button,
};
use crate::theme::M3Tokens;
use gpui::{ClickEvent, Context, Div, MouseButton, MouseDownEvent, div, prelude::*, px};
use std::rc::Rc;

pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let results = &app.results;
    let query = app.state.active_query().map(str::to_string);
    let mut body = div().flex().flex_col().gap_5().w_full();

    if query.is_none() {
        body = body.child(empty_state(
            tokens,
            "Search Apple Music",
            if app.runtime.is_authenticated() {
                "Type in the search bar above to search the Apple Music catalog and your library."
            } else {
                "Type in the search bar above to filter songs, albums, artists, and playlists."
            },
        ));
    } else if results.is_empty() {
        body = body.child(empty_state(
            tokens,
            "No matches",
            if app.runtime.is_authenticated() {
                "Apple Music has no results for that query yet, and the cache has no matches."
            } else {
                "Nothing in the cached library matches that query."
            },
        ));
    } else {
        let rows = results.track_rows(usize::MAX);
        if !rows.is_empty() {
            body = body.child(section_header(
                tokens,
                "Songs",
                Some(&format!("{} matches", rows.len())),
            ));
            let mut list = div().flex().flex_col().gap_1().w_full();
            for (index, row) in rows.iter().enumerate() {
                let play = cx.listener(
                    move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                        app.play_search_song(index, cx)
                    },
                );
                let ctx = cx.listener(
                    move |app: &mut AppleMusicApp, event: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        if let Some(song) = app.results.songs.get(index).cloned() {
                            app.open_context_menu(
                                ContextMenuTarget::Song {
                                    song,
                                    source: SongPlaySource::SearchSong(index),
                                },
                                event.position,
                                cx,
                            );
                        }
                    },
                );
                list = list.child(
                    track_button(tokens, &app.artwork, row, "search-track", index)
                        .on_click(play)
                        .on_mouse_down(MouseButton::Right, ctx),
                );
            }
            body = body.child(list);
        }

        let cards = results.cards(usize::MAX);
        if !cards.is_empty() {
            let open: CardOpen = Rc::new(cx.processor(
                |app: &mut AppleMusicApp, index: usize, _window, cx| {
                    let cards = app.results.cards(usize::MAX);
                    if let Some(card) = cards.get(index).cloned() {
                        app.play_collection(&card, cx);
                    }
                },
            ));
            let quick_play: CardOpen = Rc::new(cx.processor(
                |app: &mut AppleMusicApp, index: usize, _window, cx| {
                    let cards = app.results.cards(usize::MAX);
                    if let Some(card) = cards.get(index).cloned() {
                        app.quick_play_collection(card, cx);
                    }
                },
            ));
            let search_ctx_proc = cx.processor(
                |app: &mut AppleMusicApp,
                 (index, pos): (usize, gpui::Point<gpui::Pixels>),
                 _window,
                 cx| {
                    let cards = app.results.cards(usize::MAX);
                    if let Some(card) = cards.get(index).cloned() {
                        app.open_context_menu(ContextMenuTarget::Collection { card }, pos, cx);
                    }
                },
            );
            let search_ctx: CardContextMenu =
                Rc::new(move |index, pos, window, cx| search_ctx_proc((index, pos), window, cx));
            body = body.child(section_header(
                tokens,
                "Albums, playlists, and artists",
                Some(&format!("{} matches", cards.len())),
            ));
            body = body.child(card_grid(
                tokens,
                &app.artwork,
                &cards,
                "search-card",
                app.content_width,
                open,
                quick_play,
                Some(search_ctx),
            ));
        }
    }

    let heading = match query.as_deref() {
        Some(q) => format!("Results for \"{q}\""),
        None => "Search".to_string(),
    };
    let total = results.songs.len()
        + results.albums.len()
        + results.artists.len()
        + results.playlists.len();

    div()
        .id("search")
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
                .justify_between()
                .gap_3()
                .child(headline(tokens, heading, tokens.type_scale.headline_medium))
                .child(chip(
                    tokens,
                    if query.is_some() {
                        format!("{total} results")
                    } else if app.runtime.is_authenticated() {
                        "Apple Music".to_string()
                    } else {
                        "Local library".to_string()
                    },
                )),
        )
        .child(body)
}

/// Kept for callers that want the results header without re-deriving the query.
pub fn results_caption(tokens: &M3Tokens, count: usize) -> Div {
    caption(tokens, format!("{count} results"))
}
