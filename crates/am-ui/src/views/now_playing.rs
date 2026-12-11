//! Now Playing screen: large artwork, transport, and the Up Next preview.

use crate::app::AppleMusicApp;
use crate::components::now_playing::attach;
use crate::components::seekbar::{expressive_seekbar, volume_slider};
use crate::components::widgets::{
    artwork_view, caption, chip, circle_button, headline, section_header, track_button,
    transport_icon,
};
use crate::state::UiState;
use crate::theme::M3Tokens;
use crate::views::app_repeat_label;
use gpui::{ClickEvent, Context, Div, FontWeight, div, prelude::*, px};

pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let (title, artist, album, seed, artwork_url) = match app.state.now_playing.as_ref() {
        Some(now) => (
            now.title().to_string(),
            now.artist().to_string(),
            now.album().to_string(),
            now.seed,
            now.item.artwork_url.clone(),
        ),
        None => (
            "Nothing playing".into(),
            String::new(),
            String::new(),
            tokens.theme.seed,
            None,
        ),
    };

    let left = div()
        .flex()
        .flex_col()
        .items_center()
        .gap_5()
        .w(px(300.0))
        .child(artwork_view(
            &app.artwork,
            artwork_url.as_deref(),
            seed,
            280.0,
            tokens.shape.extra_extra_large,
            "\u{266B}",
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w_full()
                        .text_size(px(tokens.type_scale.headline_small))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tokens.fg())
                        .text_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(caption(tokens, artist)),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(caption(tokens, album)),
                ),
        );

    let right = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_4()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(chip(
                    tokens,
                    if app.state.is_playing() {
                        "Playing"
                    } else {
                        "Paused"
                    },
                ))
                .child(chip(tokens, app_repeat_label(app.state.repeat)))
                .child(chip(
                    tokens,
                    if app.state.shuffle {
                        "Shuffle on"
                    } else {
                        "Shuffle off"
                    },
                )),
        )
        .child(transport(tokens, &app.state, app, cx))
        .child(seek_row(tokens, &app.state, &app.dock))
        .child(up_next(app, tokens, cx));

    div()
        .id("now-playing")
        .flex()
        .gap_8()
        .p_6()
        .pb(px(116.0))
        .h_full()
        .overflow_y_scroll()
        .child(left)
        .child(right)
}

fn transport(
    tokens: &M3Tokens,
    state: &UiState,
    app: &AppleMusicApp,
    cx: &mut Context<AppleMusicApp>,
) -> Div {
    let shuffle = app.dock.shuffle.clone();
    let previous = app.dock.previous.clone();
    let play_pause = app.dock.play_pause.clone();
    let next = app.dock.next.clone();
    let repeat = app.dock.repeat.clone();
    let to_lyrics = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.state.navigate(crate::state::Route::Lyrics);
            cx.notify();
        },
    );

    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_3()
        .child(attach(
            circle_button(
                ("np-shuffle", 0usize),
                tokens,
                "\u{21C4}",
                40.0,
                state.shuffle,
            ),
            shuffle,
        ))
        .child(attach(
            circle_button(("np-prev", 0usize), tokens, "\u{25C0}\u{25C0}", 48.0, false),
            previous,
        ))
        .child(attach(play_button(tokens, state.is_playing()), play_pause))
        .child(attach(
            circle_button(("np-next", 0usize), tokens, "\u{25B6}\u{25B6}", 48.0, false),
            next,
        ))
        .child(attach(
            circle_button(
                ("np-repeat", 0usize),
                tokens,
                "\u{21BB}",
                40.0,
                state.repeat != am_core::RepeatMode::Off,
            ),
            repeat,
        ))
        .child(
            circle_button(("np-lyrics", 0usize), tokens, "\u{266B}", 40.0, false)
                .on_click(to_lyrics),
        )
}

/// Big centred play/pause control: two rounded bars or a filled triangle.
fn play_button(tokens: &M3Tokens, playing: bool) -> gpui::Stateful<Div> {
    div()
        .id(("np-play", 0usize))
        .flex()
        .items_center()
        .justify_center()
        .size(px(64.0))
        .rounded(px(32.0))
        .bg(tokens.accent())
        .cursor_pointer()
        .hover(|style| style.opacity(0.85))
        .child(transport_icon(tokens.on_accent(), playing, 22.0))
}

fn seek_row(
    tokens: &M3Tokens,
    state: &UiState,
    actions: &crate::components::now_playing::DockActions,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .child(expressive_seekbar(
            tokens,
            "np-seek",
            state.seek_fraction(),
            state.buffered_fraction(),
            state.dragging_seek.is_some(),
            actions.seek_preview.clone(),
            actions.seek.clone(),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(caption(
                    tokens,
                    format!("{} / {}", state.position_label(), state.duration_label()),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(caption(
                            tokens,
                            format!("Volume {}%", state.volume_percent()),
                        ))
                        .child(volume_slider(
                            tokens,
                            "np-volume",
                            state.volume,
                            state.dragging_volume,
                            actions.volume_start.clone(),
                            actions.volume.clone(),
                            actions.volume_end.clone(),
                        )),
                ),
        )
}

fn up_next(app: &AppleMusicApp, tokens: &M3Tokens, cx: &mut Context<AppleMusicApp>) -> Div {
    let base = app.queue_index().map(|index| index + 1).unwrap_or(0);
    let rows = app.up_next_rows();
    let mut list = div().flex().flex_col().gap_1().w_full();
    for (offset, row) in rows.iter().take(8).enumerate() {
        let absolute = base + offset;
        let play = cx.listener(
            move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                app.play_queue_index(absolute, cx)
            },
        );
        list =
            list.child(track_button(tokens, &app.artwork, row, "np-upnext", offset).on_click(play));
    }

    let mut section = div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .child(section_header(
            tokens,
            "Up Next",
            Some(&format!("{} queued", app.state.up_next.len())),
        ));
    if app.state.up_next.is_empty() {
        section = section.child(caption(
            tokens,
            "Queue an album or a track to fill Up Next.",
        ));
    } else {
        section = section.child(list);
    }
    section
}

/// Kept for symmetry with the other screens' headline helpers.
pub fn screen_title(tokens: &M3Tokens) -> Div {
    headline(tokens, "Now Playing", tokens.type_scale.headline_large)
}
