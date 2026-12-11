//! Home screen: Jump Back In live Apple Music feed, your playlists, and quick picks.

use crate::app::AppleMusicApp;
use crate::components::cards::{CardContextMenu, CardOpen, card_grid};
use crate::components::context_menu::{ContextMenuTarget, SongPlaySource};
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{
    artwork_view, caption, filled_pill, headline, refresh_icon_button, section_header, track_button,
};
use crate::state::LibraryTab;
use crate::theme::{AlphaExt, M3Tokens};
use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};
use std::rc::Rc;

pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let playlists = app.library.cards(LibraryTab::Playlists, usize::MAX);
    let rows = app.library.track_rows(8);

    let mut feed = div()
        .id("home-feed")
        .flex()
        .flex_col()
        .gap_6()
        .p_6()
        .pb(px(116.0))
        .h_full()
        .overflow_y_scroll()
        .child(featured_hero(app, tokens, cx));

    if app.runtime.is_authenticated() {
        feed = feed.child(live_feed(app, tokens, cx));
    }

    if !playlists.is_empty() {
        let open: CardOpen = Rc::new(cx.processor(
            |app: &mut AppleMusicApp, index: usize, _window, cx| {
                let cards = app.library.cards(LibraryTab::Playlists, usize::MAX);
                if let Some(card) = cards.get(index).cloned() {
                    app.play_collection(&card, cx);
                }
            },
        ));
        let quick_play: CardOpen = Rc::new(cx.processor(
            |app: &mut AppleMusicApp, index: usize, _window, cx| {
                let cards = app.library.cards(LibraryTab::Playlists, usize::MAX);
                if let Some(card) = cards.get(index).cloned() {
                    app.quick_play_collection(card, cx);
                }
            },
        ));
        let pl_ctx_proc = cx.processor(
            |app: &mut AppleMusicApp,
             (index, pos): (usize, gpui::Point<gpui::Pixels>),
             _window,
             cx| {
                let cards = app.library.cards(LibraryTab::Playlists, usize::MAX);
                if let Some(card) = cards.get(index).cloned() {
                    app.open_context_menu(ContextMenuTarget::Collection { card }, pos, cx);
                }
            },
        );
        let pl_ctx: CardContextMenu =
            Rc::new(move |index, pos, window, cx| pl_ctx_proc((index, pos), window, cx));
        feed = feed
            .child(section_header(tokens, "Your Playlists", None))
            .child(card_grid(
                tokens,
                &app.artwork,
                &playlists,
                "home-playlist-card",
                app.content_width,
                open,
                quick_play,
                Some(pl_ctx),
            ));
    }

    if !rows.is_empty() {
        feed = feed.child(section_header(tokens, "Quick Picks", None));
        let mut list = div().flex().flex_col().gap_1().w_full();
        for (index, row) in rows.iter().enumerate() {
            let play = cx.listener(
                move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                    app.play_library_song(index, cx)
                },
            );
            let ctx = cx.listener(
                move |app: &mut AppleMusicApp, event: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                    if let Some(song) = app.library.songs.get(index).cloned() {
                        app.open_context_menu(
                            ContextMenuTarget::Song {
                                song,
                                source: SongPlaySource::LibrarySong(index),
                            },
                            event.position,
                            cx,
                        );
                    }
                },
            );
            list = list.child(
                track_button(tokens, &app.artwork, row, "home-track", index)
                    .on_click(play)
                    .on_mouse_down(MouseButton::Right, ctx),
            );
        }
        feed = feed.child(list);
    }

    feed
}

/// Recently played + heavy rotation pulled live from `am-api`.
fn live_feed(app: &AppleMusicApp, tokens: &M3Tokens, cx: &mut Context<AppleMusicApp>) -> Div {
    let refresh = cx
        .listener(|app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.refresh_feed(cx));
    let open: CardOpen = Rc::new(cx.processor(
        |app: &mut AppleMusicApp, index: usize, _window, cx| {
            if let Some(card) = app.feed.get(index).cloned() {
                app.play_collection(&card, cx);
            }
        },
    ));
    let quick_play: CardOpen = Rc::new(cx.processor(
        |app: &mut AppleMusicApp, index: usize, _window, cx| {
            if let Some(card) = app.feed.get(index).cloned() {
                app.quick_play_collection(card, cx);
            }
        },
    ));

    let mut section = div().flex().flex_col().gap_4().w_full().child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(section_header(
                tokens,
                "Jump Back In",
                Some("Recently played and heavy rotation on Apple Music"),
            ))
            .child(refresh_icon_button("home-feed-refresh", tokens).on_click(refresh)),
    );

    let feed_ctx_proc = cx.processor(
        |app: &mut AppleMusicApp,
         (index, pos): (usize, gpui::Point<gpui::Pixels>),
         _window,
         cx| {
            if let Some(card) = app.feed.get(index).cloned() {
                app.open_context_menu(ContextMenuTarget::Collection { card }, pos, cx);
            }
        },
    );
    let feed_ctx: CardContextMenu =
        Rc::new(move |index, pos, window, cx| feed_ctx_proc((index, pos), window, cx));

    section = if app.feed.is_empty() {
        section.child(caption(
            tokens,
            "No recent Apple Music activity yet — press refresh to check again.",
        ))
    } else {
        section.child(card_grid(
            tokens,
            &app.artwork,
            &app.feed,
            "home-feed-card",
            app.content_width,
            open,
            quick_play,
            Some(feed_ctx),
        ))
    };
    section
}

/// Tinted Catppuccin featured hero built from the top live-feed card (or top album).
fn featured_hero(app: &AppleMusicApp, tokens: &M3Tokens, cx: &mut Context<AppleMusicApp>) -> Div {
    let featured = app
        .feed
        .first()
        .cloned()
        .or_else(|| app.library.rotation(1).into_iter().next());

    let seed = featured
        .as_ref()
        .map(|card| card.seed)
        .unwrap_or_else(|| app.library.hero_seed());
    let artwork_url = featured.as_ref().and_then(|card| card.artwork.clone());
    let (eyebrow, title, subtitle) = match featured.as_ref() {
        Some(card) => (
            "Featured for you",
            card.title.clone(),
            card.subtitle.clone(),
        ),
        None => (
            "Welcome back",
            "Apple Music".to_string(),
            "Play something from your library or search the catalog".to_string(),
        ),
    };

    let play_card = featured.clone();
    let on_play = cx.listener(
        move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            if let Some(card) = play_card.clone() {
                app.quick_play_collection(card, cx);
            } else {
                app.play_library_song(0, cx);
            }
        },
    );
    let on_random = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.play_random_album(cx);
        },
    );
    let open_card = featured.clone();
    let on_open = cx.listener(
        move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            if let Some(card) = open_card.clone() {
                app.open_collection(card, cx);
            }
        },
    );

    let top = tokens.theme.surface_container_low.mix(seed, 0.28);
    let bottom = tokens.theme.surface_container_high.mix(seed, 0.10);
    let art_size = 136.0;
    let art_radius = tokens.shape.extra_large;

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .p_6()
        .rounded(px(tokens.shape.extra_extra_large))
        .bg(linear_gradient(
            120.0,
            linear_color_stop(top.hsla(), 0.0),
            linear_color_stop(bottom.hsla(), 1.0),
        ))
        .border_1()
        .border_color(tokens.outline_variant().with_alpha(0.6))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(tokens.type_scale.label_medium))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.accent())
                        .child(eyebrow),
                )
                .child(
                    div()
                        .text_size(px(tokens.type_scale.headline_large))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tokens.fg())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(tokens.type_scale.body_medium))
                        .text_color(tokens.fg_variant())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(subtitle),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .pt_2()
                        .child(filled_pill("home-play", tokens, "\u{25B6}  Play").on_click(on_play))
                        .child(
                            div()
                                .id("home-random-album")
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_4()
                                .py_2()
                                .rounded(px(tokens.shape.full))
                                .bg(tokens.accent_container())
                                .text_color(tokens.on_accent_container())
                                .text_size(px(tokens.type_scale.label_large))
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .hover(|style| style.opacity(0.88))
                                .on_click(on_random)
                                .child(icon(Icon::Dices, 15.0, tokens.on_accent_container()))
                                .child("Random Album"),
                        ),
                ),
        )
        .child(
            div()
                .id("home-hero-art")
                .flex_shrink_0()
                .rounded(px(art_radius))
                .border_1()
                .border_color(tokens.fg().with_alpha(0.10))
                .shadow_lg()
                .cursor_pointer()
                .on_click(on_open)
                .child(artwork_view(
                    &app.artwork,
                    artwork_url.as_deref(),
                    seed,
                    art_size,
                    art_radius,
                    "\u{266B}",
                )),
        )
}

/// Shared helper for headline text inside cards; kept here to avoid duplication.
pub fn title_block(tokens: &M3Tokens, title: &str, subtitle: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(headline(tokens, title, tokens.type_scale.title_large))
        .child(caption(tokens, subtitle))
}
