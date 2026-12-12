//! Synced lyrics sidebar & screen: gliding highlight pill and smooth auto-following scroll.

use crate::app::AppleMusicApp;
use crate::components::widgets::{artwork_view, caption, empty_state};
use crate::state::RightPanel;
use crate::theme::AlphaExt;
use crate::theme::M3Tokens;
use crate::views::sidebar_shell;
use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Div, FontWeight, div, point, prelude::*, px,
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
                    app.lyric_anim_id = app.lyric_anim_id.wrapping_add(1);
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
        .relative()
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

    // Child 0: gliding highlight pill that smoothly moves from the previous lyric
    // to the active lyric while also interpolating the scroll viewport smoothly.
    let highlight_pill = if let Some((to_y, to_h)) = app.lyric_hl_to {
        let (from_y, from_h) = app.lyric_hl_from.unwrap_or((to_y, to_h));
        let scroll_handle = app.lyrics_scroll.clone();
        let scroll_anim = app.lyric_scroll_anim;
        let follow = app.state.lyrics_follow;
        let bg = tokens.accent_container().with_alpha(0.6);
        div()
            .absolute()
            .left_3()
            .right_3()
            .rounded(px(tokens.shape.large))
            .bg(bg)
            .with_animation(
                ("lyric-glide", app.lyric_anim_id),
                Animation::new(Duration::from_millis(320))
                    .with_easing(|t| 1.0 - (1.0 - t).powi(4)),
                move |el, delta| {
                    let y = from_y + (to_y - from_y) * delta;
                    let h = from_h + (to_h - from_h) * delta;
                    if follow && let Some((sy0, sy1)) = scroll_anim {
                        let sy = sy0 + (sy1 - sy0) * delta;
                        scroll_handle.set_offset(point(px(0.0), px(-sy)));
                    }
                    el.top(px(y)).h(px(h))
                },
            )
            .into_any_element()
    } else {
        div().absolute().h(px(0.0)).into_any_element()
    };

    // Child 0 = highlight pill, Child 1 = top spacer, Children 2..=N+1 = lyric lines.
    scroll = scroll
        .child(highlight_pill)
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
                app.lyric_anim_id = app.lyric_anim_id.wrapping_add(1);
                app.scroll_lyric_into_view(index);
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

        let mut row = div()
            .id(("lyric-line", index))
            .px_3p5()
            .py_2()
            .w_full()
            .flex_shrink_0()
            .rounded(px(tokens.shape.large))
            .cursor_pointer()
            .on_click(jump)
            .text_size(px(if is_active { 17.5 } else { 15.0 }))
            .line_height(px(if is_active { 24.0 } else { 21.0 }))
            .font_weight(if is_active {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(text_color)
            .child(line.text.clone());

        if !is_active {
            row = row.hover(move |style| style.bg(hover).opacity(1.0));
        } else if app.lyric_hl_to.is_none() {
            // Fallback fill only on the single frame before bounds are first measured.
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

    content.child(scroll)
}
