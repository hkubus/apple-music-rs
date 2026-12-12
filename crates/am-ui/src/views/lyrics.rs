//! Synced lyrics sidebar & screen: auto-following, animated timed lines with live vocal progress.

use crate::app::AppleMusicApp;
use crate::components::widgets::{artwork_view, caption, empty_state};
use crate::state::RightPanel;
use crate::theme::AlphaExt;
use crate::theme::M3Tokens;
use crate::views::sidebar_shell;
use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Div, FontWeight, div, prelude::*, px, relative,
};
use std::time::Duration;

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

    let mut content = div().flex().flex_col().flex_1().min_h_0().w_full();

    if let Some(now) = app.state.now_playing.as_ref() {
        let follow = cx.listener(
            |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
                app.state.lyrics_follow = !app.state.lyrics_follow;
                if app.state.lyrics_follow
                    && let Some(ix) = app.state.active_lyric_index()
                {
                    app.scroll_lyric_into_view(ix);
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

    let mut scroll = div()
        .id("lyrics-scroll")
        .track_scroll(&app.lyrics_scroll)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px_3()
        .py_3()
        .gap_1p5();

    let Some(lyrics) = app.state.lyrics.as_ref() else {
        scroll = scroll.child(div().p_2().child(empty_state(
            tokens,
            "No synced lyrics",
            if app.runtime.is_authenticated() {
                "Apple Music has no synced lyrics for this track."
            } else {
                "Play a track to see synced lyrics here."
            },
        )));
        return content.child(scroll);
    };

    // Child 0: small top breathing room so early lines can sit comfortably in view.
    scroll = scroll.child(div().h(px(32.0)).flex_shrink_0());

    let hover = tokens.fg().with_alpha(0.06);
    let pos_ms = app.state.position_ms;

    // Children 1..=N: each lyric line is a direct child so `lyrics_scroll.bounds_for_item(index + 1)`
    // resolves the exact line bounds for smooth auto-following.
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
                app.scroll_lyric_into_view(index);
            },
        );

        if is_active {
            let line_span = line.end_ms.saturating_sub(line.start_ms).max(400);
            let progress = ((pos_ms.saturating_sub(line.start_ms)) as f32 / line_span as f32)
                .clamp(0.0, 1.0);
            let active_bg = tokens.accent_container().with_alpha(0.55);
            let bar_track = tokens.accent().with_alpha(0.18);
            let bar_fill = tokens.accent();

            let active_row = div()
                .id(("lyric-line", index))
                .flex()
                .flex_col()
                .gap_2()
                .px_3p5()
                .py_2p5()
                .w_full()
                .flex_shrink_0()
                .rounded(px(tokens.shape.large))
                .bg(active_bg)
                .cursor_pointer()
                .on_click(jump)
                .child(
                    div()
                        .text_size(px(18.5))
                        .line_height(px(25.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tokens.on_accent_container())
                        .child(line.text.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .rounded(px(2.0))
                        .bg(bar_track)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(progress))
                                .rounded(px(2.0))
                                .bg(bar_fill),
                        ),
                )
                .with_animation(
                    ("lyric-active", app.lyric_anim_id),
                    Animation::new(Duration::from_millis(240))
                        .with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                    |el, delta| {
                        el.opacity(0.6 + 0.4 * delta)
                            .mt(px(4.0 * (1.0 - delta)))
                    },
                );
            scroll = scroll.child(active_row);
        } else {
            let text_alpha = if is_past {
                0.38
            } else if is_next {
                0.86
            } else {
                0.68
            };
            let row = div()
                .id(("lyric-line", index))
                .px_3p5()
                .py_1p5()
                .w_full()
                .flex_shrink_0()
                .rounded(px(tokens.shape.medium))
                .cursor_pointer()
                .on_click(jump)
                .hover(move |style| style.bg(hover).opacity(1.0))
                .text_size(px(15.0))
                .line_height(px(21.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg().with_alpha(text_alpha))
                .child(line.text.clone());
            scroll = scroll.child(row);
        }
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

    content.child(scroll)
}
