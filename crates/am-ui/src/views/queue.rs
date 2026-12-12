//! Queue sidebar & screen: Up Next & History tabs with rewind, autoplay, and context menus.

use crate::app::AppleMusicApp;
use crate::components::context_menu::ContextMenuTarget;
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{empty_state, track_button};
use crate::state::{QueueTab, RightPanel};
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
    let tab = app.state.queue_tab;
    let body = match tab {
        QueueTab::UpNext => render_up_next(app, tokens, cx),
        QueueTab::History => render_history(app, tokens, cx),
    };

    let select_up_next = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.select_queue_tab(QueueTab::UpNext, cx);
    });
    let select_history = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.select_queue_tab(QueueTab::History, cx);
    });
    let toggle_autoplay = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| app.toggle_autoplay(cx),
    );
    let clear_up_next = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| app.clear_up_next(cx),
    );
    let clear_history = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| app.clear_queue_history(cx),
    );

    let hover = tokens.fg().with_alpha(0.10);
    let tab_pill = |id: &'static str, label: String, active: bool| {
        let fg = if active {
            tokens.on_accent_container()
        } else {
            tokens.fg_variant()
        };
        let bg = if active {
            tokens.accent_container()
        } else {
            tokens.fg().with_alpha(0.05)
        };
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded(px(tokens.shape.full))
            .bg(bg)
            .text_size(px(tokens.type_scale.label_small))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .cursor_pointer()
            .hover(move |s| s.opacity(0.88))
            .child(label)
    };

    let tabs = div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            tab_pill(
                "queue-tab-upnext",
                format!("Up Next ({})", app.state.up_next.len()),
                tab == QueueTab::UpNext,
            )
            .on_click(select_up_next),
        )
        .child(
            tab_pill(
                "queue-tab-history",
                format!("History ({})", app.state.queue_history.len()),
                tab == QueueTab::History,
            )
            .on_click(select_history),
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

    let mut header_right = div().flex().items_center().gap_1p5();

    if tab == QueueTab::UpNext {
        header_right = header_right.child(
            div()
                .id("queue-autoplay-toggle")
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded(px(13.0))
                .bg(autoplay_bg)
                .cursor_pointer()
                .hover(|s| s.opacity(0.88))
                .on_click(toggle_autoplay)
                .child(icon(Icon::Infinity, 14.0, autoplay_fg)),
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
                    .on_click(clear_up_next)
                    .child("Clear"),
            );
        }
    } else if !app.state.queue_history.is_empty() {
        header_right = header_right.child(
            div()
                .id("queue-history-clear")
                .px_2p5()
                .py_1()
                .rounded(px(tokens.shape.full))
                .bg(tokens.fg().with_alpha(0.06))
                .text_size(px(tokens.type_scale.label_small))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg_variant())
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(clear_history)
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
                .px_3()
                .py_2p5()
                .border_b_1()
                .border_color(tokens.outline_variant().with_alpha(0.25))
                .child(tabs)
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

fn render_up_next(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> gpui::AnyElement {
    let base = app.queue_index().map(|index| index + 1).unwrap_or(0);
    let rows = app.up_next_rows();
    if rows.is_empty() {
        return div()
            .p_2()
            .child(empty_state(
                tokens,
                "Queue is empty",
                "Play an album or track and the rest of the collection appears here.",
            ))
            .into_any_element();
    }

    let mut list = div().flex().flex_col().gap_0p5().pb_6().w_full();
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
    list.into_any_element()
}

fn render_history(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> gpui::AnyElement {
    let rows = app.history_rows();
    if rows.is_empty() {
        return div()
            .p_2()
            .child(empty_state(
                tokens,
                "No history yet",
                "Tracks you play or skip past appear here so you can jump right back.",
            ))
            .into_any_element();
    }

    let mut list = div().flex().flex_col().gap_0p5().pb_6().w_full();
    for (idx, (item, row)) in rows.into_iter().enumerate() {
        let play_item = item.clone();
        let play = cx.listener(
            move |app: &mut AppleMusicApp, _event: &ClickEvent, _w, cx| {
                app.play_history_item(play_item.clone(), cx);
            },
        );
        let ctx_item = item;
        let ctx = cx.listener(
            move |app: &mut AppleMusicApp, event: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                app.open_context_menu(
                    ContextMenuTarget::QueueItem {
                        index: 0,
                        item: ctx_item.clone(),
                        can_move_up: false,
                        can_move_down: false,
                    },
                    event.position,
                    cx,
                );
            },
        );
        list = list.child(
            track_button(tokens, &app.artwork, &row, "history-track", idx)
                .on_click(play)
                .on_mouse_down(MouseButton::Right, ctx),
        );
    }
    list.into_any_element()
}
