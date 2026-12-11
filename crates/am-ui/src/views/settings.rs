//! Settings: live backend diagnostics, appearance, and credential entry.
//!
//! This is the screen that explains why the app sounds (or does not sound) the
//! way it does, and the one place where saving a `Music-User-Token` hot-swaps the
//! Widevine CDM backend and the Apple Music API client without a restart.

use crate::app::AppleMusicApp;
use crate::components::widgets::{caption, chip, filled_pill, headline, section_header};
use crate::state::Route;
use crate::theme::AlphaExt;
use crate::theme::M3Tokens;
use gpui::{ClickEvent, Context, Div, FontWeight, KeyDownEvent, div, prelude::*, px};

pub fn render(
    app: &AppleMusicApp,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> impl IntoElement {
    div()
        .id("settings")
        .flex()
        .flex_col()
        .gap_5()
        .p_6()
        .pb(px(116.0))
        .h_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(headline(
                    tokens,
                    "Settings",
                    tokens.type_scale.headline_large,
                ))
                .child(chip(tokens, Route::Settings.label())),
        )
        .child(backend_card(app, tokens))
        .child(appearance_card(app, tokens, cx))
        .child(account_card(app, tokens, cx))
}

/// Card shell shared by every Settings block.
fn card(tokens: &M3Tokens, title: &str, subtitle: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .rounded(px(tokens.shape.extra_large))
        .bg(tokens.surface_low())
        .child(section_header(tokens, title, Some(subtitle)))
}

/// One `label: value` line, wrapping the value rather than the label.
fn row(tokens: &M3Tokens, label: &str, value: impl Into<String>) -> Div {
    div()
        .flex()
        .items_start()
        .gap_3()
        .child(
            div()
                .w(px(190.0))
                .text_size(px(tokens.type_scale.label_medium))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg_variant())
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(tokens.type_scale.body_small))
                .text_color(tokens.fg())
                .child(value.into()),
        )
}

fn backend_card(app: &AppleMusicApp, tokens: &M3Tokens) -> Div {
    let status = app.runtime.status();
    let config = app.runtime.config();
    let cdm_path = app
        .runtime
        .cdm_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| {
            "not found — install Google Chrome or Chromium, or set `cdm_path` in config.toml"
                .to_string()
        });
    let mpris = if app.runtime.mpris_connected() {
        "connected (org.mpris.MediaPlayer2.apple_music_rs)"
    } else {
        "not connected — no session D-Bus on this system"
    };
    let cache = app
        .runtime
        .cache_stats()
        .map(|stats| {
            format!(
                "{} songs \u{00b7} {} albums \u{00b7} {} artists \u{00b7} {} playlists",
                stats.songs, stats.albums, stats.artists, stats.playlists
            )
        })
        .unwrap_or_else(|| "unavailable".to_string());
    let artwork = app
        .runtime
        .artwork_dir()
        .map(|dir| {
            format!(
                "{} ({} cached thumbnails)",
                dir.display(),
                app.artwork.len()
            )
        })
        .unwrap_or_else(|| "unavailable".to_string());

    card(
        tokens,
        "Playback backend",
        "What the window is actually driving right now",
    )
    .child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_1()
                    .rounded(px(tokens.shape.full))
                    .bg(if status.is_live() {
                        tokens.accent()
                    } else {
                        tokens.accent_container()
                    })
                    .text_color(if status.is_live() {
                        tokens.on_accent()
                    } else {
                        tokens.on_accent_container()
                    })
                    .text_size(px(tokens.type_scale.label_medium))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(status.headline()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(caption(tokens, status.detail())),
            ),
    )
    .child(row(
        tokens,
        "Configured backend",
        format!("{:?} (config.toml)", config.backend),
    ))
    .child(row(tokens, "libwidevinecdm.so", cdm_path))
    .child(row(tokens, "Storefront", app.runtime.storefront()))
    .child(row(tokens, "MPRIS2 D-Bus", mpris))
    .child(row(tokens, "Library cache", cache))
    .child(row(tokens, "Artwork cache", artwork))
}

fn appearance_card(app: &AppleMusicApp, tokens: &M3Tokens, cx: &mut Context<AppleMusicApp>) -> Div {
    let toggle = cx
        .listener(|app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.toggle_theme(cx));
    let dark = app.tokens.is_dark();

    card(
        tokens,
        "Appearance",
        "Catppuccin palette with a Material 3 Expressive layout, seeded by the playing artwork",
    )
    .child(row(
        tokens,
        "Active scheme",
        if dark {
            "Dark (Catppuccin Mocha)"
        } else {
            "Light (Catppuccin Latte)"
        },
    ))
    .child(row(
        tokens,
        "Accent family",
        format!(
            "{} \u{00b7} snapped from seed {}",
            app.tokens.theme.accent().name,
            app.tokens.theme.seed.to_hex()
        ),
    ))
    .child(
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                filled_pill(
                    "settings-theme",
                    tokens,
                    if dark {
                        "Switch to light"
                    } else {
                        "Switch to dark"
                    },
                )
                .on_click(toggle),
            )
            .child(caption(
                tokens,
                "Catppuccin Mocha and Latte share the same accent, so only the surfaces and text flip.",
            )),
    )
}

fn account_card(app: &AppleMusicApp, tokens: &M3Tokens, cx: &mut Context<AppleMusicApp>) -> Div {
    let focus = cx.listener(|app: &mut AppleMusicApp, _event: &ClickEvent, window, cx| {
        app.focus_token_field(window, cx)
    });
    let typed = cx.listener(
        |app: &mut AppleMusicApp, event: &KeyDownEvent, _window, cx| {
            app.handle_token_key(event, cx)
        },
    );
    let save = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| app.connect_tokens(cx),
    );
    let clear = cx.listener(
        |app: &mut AppleMusicApp, _event: &ClickEvent, _window, cx| {
            app.state.clear_token_input();
            cx.notify();
        },
    );

    let typed_display = app.state.token_display();
    let has_input = !typed_display.is_empty();
    let field_text = if has_input {
        typed_display
    } else {
        "Paste your Music-User-Token".to_string()
    };

    let current = match app
        .runtime
        .tokens()
        .and_then(|tokens| tokens.music_user_token)
    {
        Some(token) => format!("configured ({} chars)", token.chars().count()),
        None => "not set".to_string(),
    };

    let field = div()
        .id("settings-token-field")
        .flex()
        .items_center()
        .gap_3()
        .px_5()
        .py_3()
        .w_full()
        .rounded(px(tokens.shape.full))
        .bg(tokens.surface_high())
        .border_1()
        .border_color(if app.state.settings_focused {
            tokens.accent()
        } else {
            tokens.outline_variant()
        })
        .cursor_text()
        .track_focus(&app.token_focus)
        .on_key_down(typed)
        .on_click(focus)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(tokens.type_scale.body_large))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if has_input {
                    tokens.fg()
                } else {
                    tokens.fg_variant()
                })
                .child(field_text),
        )
        .child(
            div()
                .id("settings-token-clear")
                .px_3()
                .py_1()
                .rounded(px(tokens.shape.full))
                .bg(tokens.fg().with_alpha(0.06))
                .text_color(tokens.fg_variant())
                .text_size(px(tokens.type_scale.label_medium))
                .cursor_pointer()
                .hover(|style| style.opacity(0.85))
                .on_click(clear)
                .child("Clear"),
        );

    card(
        tokens,
        "Account",
        "Personal-use credentials stored with 0600 permissions",
    )
    .child(row(tokens, "Music-User-Token", current))
    .child(row(
        tokens,
        "Developer token",
        "fetched automatically from music.apple.com",
    ))
    .child(field)
    .child(
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(filled_pill("settings-save", tokens, "Save & Connect").on_click(save))
            .child(caption(
                tokens,
                "Paste with Ctrl+V (Cmd+V on macOS), or `am auth set --music-user-token …` on the CLI.",
            )),
    )
    .child(caption(
        tokens,
        "Saving writes tokens.toml, fetches the public developer token when needed, and reloads the Widevine CDM backend and API client in place.",
    ))
}
