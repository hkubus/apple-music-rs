//! Synced lyrics sidebar & screen: scrollable timed lines with the active line highlighted.

use crate::app::AppleMusicApp;
use crate::components::widgets::{artwork_view, caption, empty_state};
use crate::state::RightPanel;
use crate::theme::AlphaExt;
use crate::theme::M3Tokens;
use crate::views::sidebar_shell;
use gpui::{ClickEvent, Context, Div, FontWeight, div, prelude::*, px};

/// Render the Lyrics panel inside the right-hand sidebar.
pub fn render_sidebar(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let body = render_body(app, tokens, cx).into_any_element();
    sidebar_shell(tokens, RightPanel::Lyrics, cx, body)
}

/// Render Lyrics as a standalone view (kept for direct route compatibility).
pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .h_full()
        .pb(px(116.0))
        .child(render_body(app, tokens, cx))
}

fn render_body(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> Div {
    let active = app.state.active_lyric_index();
    let lines = lyrics_lines(app, tokens, active, cx);

    let mut content = div().flex().flex_col().flex_1().min_h_0().w_full();

    if let Some(now) = app.state.now_playing.as_ref() {
        let follow = cx.listener(
            |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
                app.state.lyrics_follow = !app.state.lyrics_follow;
                cx.notify();
            },
        );
        let follow_bg = if app.state.lyrics_follow {
            tokens.accent_container()
        } else {
            tokens.fg().with_alpha(0.06)
        };
        let follow_fg = if app.state.lyrics_follow {
            tokens.on_accent_container()
        } else {
            tokens.fg_variant()
        };

        content = content.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(tokens.outline_variant().with_alpha(0.25))
                .child(div().flex_shrink_0().child(artwork_view(
                    &app.artwork,
                    now.item.artwork_url.as_deref(),
                    now.seed,
                    40.0,
                    tokens.shape.medium,
                    "\u{266B}",
                )))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w_full()
                                .text_size(px(tokens.type_scale.body_medium))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.fg())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(now.title().to_string()),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(tokens.type_scale.label_small))
                                .text_color(tokens.fg_variant())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(now.artist().to_string()),
                        ),
                )
                .child(
                    div()
                        .id("lyrics-follow")
                        .flex_shrink_0()
                        .px_2p5()
                        .py_1()
                        .rounded(px(tokens.shape.full))
                        .bg(follow_bg)
                        .text_color(follow_fg)
                        .text_size(px(tokens.type_scale.label_small))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(|style| style.opacity(0.85))
                        .on_click(follow)
                        .child(if app.state.lyrics_follow {
                            "Follow"
                        } else {
                            "Manual"
                        }),
                ),
        );
    }

    content.child(
        div()
            .id("lyrics-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_3()
            .child(lines),
    )
}

fn lyrics_lines(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    active: Option<usize>,
    cx: &mut Context<AppleMusicApp>,
) -> Div {
    let Some(lyrics) = app.state.lyrics.as_ref() else {
        return div().p_2().child(empty_state(
            tokens,
            "No synced lyrics",
            if app.runtime.is_authenticated() {
                "Apple Music has no synced lyrics for this track."
            } else {
                "Play a track to see synced lyrics here."
            },
        ));
    };

    let hover = tokens.fg().with_alpha(0.06);
    let mut column = div().flex().flex_col().gap_1p5().pb_6().w_full();

    for (index, line) in lyrics.lines.iter().enumerate() {
        let is_active = active == Some(index);
        let seek_ms = line.start_ms;
        let jump = cx.listener(
            move |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
                let duration = app.state.duration_ms();
                let fraction = if duration > 0 {
                    seek_ms as f32 / duration as f32
                } else {
                    0.0
                };
                app.seek_to(fraction, cx);
            },
        );

        let mut row = div()
            .id(("lyric-line", index))
            .px_3()
            .py_2()
            .w_full()
            .rounded(px(tokens.shape.medium))
            .cursor_pointer()
            .on_click(jump)
            .hover(move |style| style.bg(hover))
            .text_size(px(if is_active { 17.5 } else { 15.0 }))
            .font_weight(if is_active {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if is_active {
                tokens.on_accent_container()
            } else {
                tokens.fg_variant()
            });

        if is_active {
            row = row.bg(tokens.accent_container()).child(line.text.clone());
        } else {
            row = row.child(line.text.clone());
        }
        column = column.child(row);
    }

    column.child(div().px_3().pt_3().child(caption(
        tokens,
        if app.runtime.is_authenticated() {
            "Synced TTML lyrics from Apple Music"
        } else {
            "Demo lyrics (sign in via Settings for live lyrics)"
        },
    )))
}
