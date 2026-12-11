//! Queue sidebar & screen: Up Next list with jump-to-track and shuffle status.

use crate::app::AppleMusicApp;
use crate::components::context_menu::ContextMenuTarget;
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{chip, empty_state, track_button};
use crate::state::RightPanel;
use crate::theme::{AlphaExt, M3Tokens};
use crate::views::sidebar_shell;
use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, div, prelude::*, px,
};

/// Render the Queue panel inside the right-hand sidebar.
pub fn render_sidebar(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    let body = render_body(app, tokens, cx).into_any_element();
    sidebar_shell(tokens, RightPanel::Queue, cx, body)
}

/// Render Queue as a standalone view (kept for direct route compatibility).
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
    let base = app.queue_index().map(|index| index + 1).unwrap_or(0);
    let rows = app.up_next_rows();
    let mut list = div().flex().flex_col().gap_1().pb_6().w_full();

    let total_up_next = rows.len();
    for (offset, row) in rows.iter().enumerate() {
        let absolute = base + offset;
        let play = cx.listener(
            move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                app.play_queue_index(absolute, cx)
            },
        );
        let can_move_up = offset > 0;
        let can_move_down = offset + 1 < total_up_next;
        let ctx = cx.listener(
            move |app: &mut AppleMusicApp, event: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                if let Some(item) = app.state.up_next.get(offset).cloned() {
                    app.open_context_menu(
                        ContextMenuTarget::QueueItem {
                            index: absolute,
                            item,
                            can_move_up,
                            can_move_down,
                        },
                        event.position,
                        cx,
                    );
                }
            },
        );
        list = list.child(
            track_button(tokens, &app.artwork, row, "queue-track", offset)
                .on_click(play)
                .on_mouse_down(MouseButton::Right, ctx),
        );
    }

    let body = if app.state.up_next.is_empty() {
        div()
            .p_2()
            .child(empty_state(
                tokens,
                "Queue is empty",
                "Play an album or track and the rest of the collection appears here.",
            ))
            .into_any_element()
    } else {
        list.into_any_element()
    };

    let toggle_autoplay = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| app.toggle_autoplay(cx),
    );
    let clear_queue = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| app.clear_up_next(cx),
    );
    let autoplay_on = app.state.autoplay;
    let autoplay_fg = if autoplay_on {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };
    let autoplay_bg = if autoplay_on {
        tokens.accent_container()
    } else {
        tokens.fg().with_alpha(0.06)
    };
    let hover = tokens.fg().with_alpha(0.10);

    let mut header_right = div().flex().items_center().gap_1p5().child(
        div()
            .id("queue-autoplay-toggle")
            .flex()
            .items_center()
            .gap_1()
            .px_2p5()
            .py_1()
            .rounded(px(tokens.shape.full))
            .bg(autoplay_bg)
            .text_size(px(tokens.type_scale.label_small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(autoplay_fg)
            .cursor_pointer()
            .hover(|s| s.opacity(0.88))
            .on_click(toggle_autoplay)
            .child(icon(Icon::Infinity, 13.0, autoplay_fg))
            .child("Autoplay"),
    );

    if !app.state.up_next.is_empty() {
        header_right = header_right.child(
            div()
                .id("queue-clear")
                .px_2p5()
                .py_1()
                .rounded(px(tokens.shape.full))
                .bg(tokens.fg().with_alpha(0.06))
                .text_size(px(tokens.type_scale.label_small))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg_variant())
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(clear_queue)
                .child("Clear"),
        );
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_2p5()
                .border_b_1()
                .border_color(tokens.outline_variant().with_alpha(0.25))
                .child(chip(tokens, format!("{} up next", app.state.up_next.len())))
                .child(header_right),
        )
        .child(
            div()
                .id("queue-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_3()
                .py_3()
                .child(body),
        )
}
