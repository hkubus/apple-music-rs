//! Expressive navigation rail: Home / Library / Search at top, profile +
//! Settings pill pinned at the bottom.

use crate::components::widgets::RAIL_WIDTH;
use crate::state::Route;
use crate::theme::{AlphaExt, M3Tokens};
use gpui::{App, Div, FontWeight, Stateful, Window, div, prelude::*, px};
use std::rc::Rc;

/// Callback invoked when a rail destination is chosen.
pub type RouteSelect = Rc<dyn Fn(Route, &mut Window, &mut App)>;

/// Vertical navigation rail:
/// - Top: primary browse destinations (`Home`, `Library`, `Search`) with large icons.
/// - Bottom: user profile / Settings pill that opens `Route::Settings`.
pub fn navigation_rail(tokens: &M3Tokens, active: Route, on_select: RouteSelect) -> Div {
    let mut rail = div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .w(px(RAIL_WIDTH))
        .h_full()
        .py_5()
        .bg(tokens.surface_low())
        .border_r_1()
        .border_color(tokens.outline_variant());

    for (index, route) in Route::RAIL_PRIMARY.into_iter().enumerate() {
        let select = on_select.clone();
        rail = rail.child(nav_pill(
            tokens,
            route,
            route == active,
            index,
            move |window, cx| select(route, window, cx),
        ));
    }

    let open_settings = on_select.clone();
    rail.child(div().flex_1()).child(profile_settings_pill(
        tokens,
        active == Route::Settings,
        move |window, cx| open_settings(Route::Settings, window, cx),
    ))
}

/// A single rail destination with a generously sized icon and clean label.
pub fn nav_pill(
    tokens: &M3Tokens,
    route: Route,
    active: bool,
    index: usize,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let foreground = if active {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };
    let hover = tokens.fg().with_alpha(0.08);
    // Normalize optical glyph sizes across Unicode symbols so every icon feels
    // balanced and clearly legible.
    let glyph_size = match route {
        Route::Home => 26.0,
        Route::Library => 23.0,
        Route::Search => 26.0,
        _ => 24.0,
    };

    let mut pill = div()
        .id(("nav-rail", index))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1()
        .py_2p5()
        .px_1()
        .w(px(RAIL_WIDTH - 20.0))
        .rounded(px(tokens.shape.extra_large))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_event, window, cx| on_click(window, cx));

    if active {
        pill = pill.bg(tokens.accent_container());
    }

    pill.child(
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(28.0))
            .text_size(px(glyph_size))
            .text_color(foreground)
            .child(route.glyph()),
    )
    .child(
        div()
            .w_full()
            .text_size(px(tokens.type_scale.label_small))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(foreground)
            .text_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(route.label()),
    )
}

/// Bottom profile pill: shows the local username / initials avatar and opens Settings.
fn profile_settings_pill(
    tokens: &M3Tokens,
    active: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let username = std::env::var("USER")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "Profile".to_string());
    let initials: String = username
        .chars()
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    let hover = tokens.fg().with_alpha(0.08);
    let label_color = if active {
        tokens.on_accent_container()
    } else {
        tokens.fg_variant()
    };

    let mut pill = div()
        .id("nav-profile-settings")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1p5()
        .py_2p5()
        .px_1()
        .w(px(RAIL_WIDTH - 20.0))
        .rounded(px(tokens.shape.extra_large))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_event, window, cx| on_click(window, cx));

    if active {
        pill = pill.bg(tokens.accent_container());
    }

    pill.child(
        div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(38.0))
            .rounded(px(19.0))
            .bg(tokens.accent())
            .text_size(px(14.0))
            .font_weight(FontWeight::BOLD)
            .text_color(tokens.on_accent())
            .child(initials),
    )
    .child(
        div()
            .w_full()
            .text_size(px(tokens.type_scale.label_small))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(label_color)
            .text_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(username),
    )
}
