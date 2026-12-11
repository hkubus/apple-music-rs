//! Queue sidebar & screen: Up Next list with jump-to-track and shuffle status.

use crate::app::AppleMusicApp;
use crate::components::widgets::{chip, empty_state, track_button};
use crate::state::RightPanel;
use crate::theme::{AlphaExt, M3Tokens};
use crate::views::sidebar_shell;
use gpui::{ClickEvent, Context, Div, div, prelude::*, px};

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

    for (offset, row) in rows.iter().enumerate() {
        let absolute = base + offset;
        let play = cx.listener(
            move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                app.play_queue_index(absolute, cx)
            },
        );
        list = list
            .child(track_button(tokens, &app.artwork, row, "queue-track", offset).on_click(play));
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
                .px_4()
                .py_2p5()
                .border_b_1()
                .border_color(tokens.outline_variant().with_alpha(0.25))
                .child(chip(tokens, format!("{} up next", app.state.up_next.len())))
                .child(chip(
                    tokens,
                    if app.state.shuffle {
                        "Shuffled"
                    } else {
                        "In order"
                    },
                )),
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
