//! Synced lyrics sidebar & screen: 60fps gliding highlight pill and smooth auto-following scroll.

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
    let active = app.state.display_lyric_index();

    let mut content = div().flex().flex_col().flex_1().min_h_0().w_full();

    if let Some(now) = app.state.now_playing.as_ref() {
        let follow = cx.listener(
            |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
                app.state.lyrics_follow = !app.state.lyrics_follow;
                if app.state.lyrics_follow
                    && let Some(ix) = app.state.display_lyric_index()
                {
                    app.scroll_lyric_into_view(ix, cx);
                }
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
                        .gap_0()
                        .child(
                            div()
                                .w_full()
                                .text_size(px(tokens.type_scale.body_medium))
                                .line_height(px(18.0))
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
                                .line_height(px(15.0))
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

    let Some(lyrics) = app.state.lyrics.as_ref() else {
        return content.child(div().p_4().child(empty_state(
            tokens,
            "No synced lyrics",
            if app.runtime.is_authenticated() {
                "Apple Music has no synced lyrics for this track."
            } else {
                "Play a track to see synced lyrics here."
            },
        )));
    };

    // Child 0 = top spacer, Children 1..=N = lyric lines.
    let mut scroll = div()
        .id("lyrics-scroll")
        .track_scroll(&app.lyrics_scroll)
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .px_3()
        .py_3()
        .gap_1p5()
        .child(div().h(px(32.0)).flex_shrink_0());

    let hover = tokens.fg().with_alpha(0.06);

    for (index, line) in lyrics.lines.iter().enumerate() {
        let is_active = active == Some(index);
        let is_past = active.is_some_and(|a| index < a);
        let is_next = active.is_some_and(|a| index == a + 1);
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
                app.scroll_lyric_into_view(index, cx);
                cx.notify();
            },
        );

        let text_color = if is_active {
            tokens.on_accent_container()
        } else if is_past {
            tokens.fg().with_alpha(0.38)
        } else if is_next {
            tokens.fg().with_alpha(0.86)
        } else {
            tokens.fg().with_alpha(0.68)
        };

        // Uniform font size & line height across all lines so activating a line
        // never triggers text reflow or pill/text misalignment.
        let mut row = div()
            .id(("lyric-line", index))
            .px_3p5()
            .py_2()
            .w_full()
            .flex_shrink_0()
            .rounded(px(tokens.shape.large))
            .cursor_pointer()
            .on_click(jump)
            .text_size(px(16.0))
            .line_height(px(23.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_color)
            .child(line.text.clone());

        if !is_active {
            row = row.hover(move |style| style.bg(hover).opacity(1.0));
        } else if app.lyric_hl_current.is_none() {
            row = row.bg(tokens.accent_container().with_alpha(0.6));
        }

        scroll = scroll.child(row);
    }

    scroll = scroll
        .child(div().px_3().pt_3().flex_shrink_0().child(caption(
            tokens,
            if app.runtime.is_authenticated() {
                "Synced TTML lyrics from Apple Music"
            } else {
                "Demo lyrics (sign in via Settings for live lyrics)"
            },
        )))
        .child(div().h(px(120.0)).flex_shrink_0());

    // Non-scrolling viewport wrapper: paints the gliding highlight pill BEHIND
    // the scrolling text in exact viewport coordinates (`content_top + scroll_offset_y`),
    // so it tracks both animated and manual scrolling pixel-for-pixel.
    let mut viewport = div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden();

    if let Some((content_top, pill_h)) = app.lyric_hl_current {
        let viewport_y = content_top + f32::from(app.lyrics_scroll.offset().y);
        viewport = viewport.child(
            div()
                .absolute()
                .left_3()
                .right_3()
                .top(px(viewport_y))
                .h(px(pill_h))
                .rounded(px(tokens.shape.large))
                .bg(tokens.accent_container().with_alpha(0.6)),
        );
    }

    content.child(viewport.child(scroll))
}
