//! Screen-level composition for the `am` window.
//!
//! Views take the app by shared reference and wire interactions through
//! `Context<AppleMusicApp>` listeners, so all mutation flows through `app.rs`.

pub mod collection;
pub mod home;
pub mod library;
pub mod lyrics;
pub mod now_playing;
pub mod queue;
pub mod search;
pub mod settings;

/// Human-readable label for the current repeat mode.
pub fn app_repeat_label(mode: am_core::RepeatMode) -> &'static str {
    match mode {
        am_core::RepeatMode::Off => "Repeat off",
        am_core::RepeatMode::All => "Repeat all",
        am_core::RepeatMode::One => "Repeat one",
    }
}

/// Shared right-hand sidebar container with a Lyrics / Queue switcher and close button.
pub fn sidebar_shell(
    tokens: &crate::theme::M3Tokens,
    active: crate::state::RightPanel,
    cx: &mut gpui::Context<crate::app::AppleMusicApp>,
    body: gpui::AnyElement,
) -> gpui::Div {
    use crate::state::RightPanel;
    use crate::theme::AlphaExt;
    use gpui::{ClickEvent, FontWeight, div, prelude::*, px};

    let open_lyrics = cx.listener(
        |app: &mut crate::app::AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.set_right_panel(RightPanel::Lyrics, cx);
        },
    );
    let open_queue = cx.listener(
        |app: &mut crate::app::AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.set_right_panel(RightPanel::Queue, cx);
        },
    );
    let close = cx.listener(
        |app: &mut crate::app::AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.close_right_panel(cx);
        },
    );

    let hover = tokens.fg().with_alpha(0.08);
    let tab_pill = |id: &'static str, label: &'static str, selected: bool| {
        let mut pill = div()
            .id(id)
            .px_3()
            .py_1()
            .rounded(px(tokens.shape.full))
            .text_size(px(tokens.type_scale.label_medium))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if selected {
                tokens.on_accent_container()
            } else {
                tokens.fg_variant()
            })
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(label);
        if selected {
            pill = pill.bg(tokens.accent_container());
        }
        pill
    };

    div()
        .occlude()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(360.0))
        .h_full()
        .bg(tokens.surface_low())
        .border_l_1()
        .border_color(tokens.outline_variant().with_alpha(0.55))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(tokens.outline_variant().with_alpha(0.35))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            tab_pill("sidebar-tab-lyrics", "Lyrics", active == RightPanel::Lyrics)
                                .on_click(open_lyrics),
                        )
                        .child(
                            tab_pill("sidebar-tab-queue", "Queue", active == RightPanel::Queue)
                                .on_click(open_queue),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-close")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.0))
                        .rounded(px(14.0))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(close)
                        .child(crate::components::icons::icon(
                            crate::components::icons::Icon::Close,
                            15.0,
                            tokens.fg_variant(),
                        )),
                ),
        )
        .child(div().flex().flex_col().flex_1().min_h_0().w_full().child(body))
}
