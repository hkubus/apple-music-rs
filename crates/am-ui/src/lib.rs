//! Material 3 Expressive `gpui` front-end for `apple-music-rs`.
//!
//! # Layers
//!
//! * [`theme`] turns one seed color (usually an album's `bg_color`) into a full
//!   Material 3 tonal scheme in CIELAB, plus the expressive shape, type, motion,
//!   and elevation tokens.
//! * [`state`] holds navigation and transport state with pure, testable
//!   transitions (no window required).
//! * [`data`] is the library/queue snapshot the screens read from, filled from
//!   `am_core::LibraryCache` and backed by a bundled demo library offline.
//! * [`components`] are the dumb-but-expressive widgets: navigation rail,
//!   floating now-playing dock, wavy seekbar, and artwork cards.
//! * [`views`] compose screens and attach listeners; [`app`] owns the root view
//!   and wires [`runtime::AppRuntime`] (Tokio, the in-process Widevine CDM
//!   backend, `am_core::PlaybackController`, MPRIS2, the live Apple Music
//!   client, and the SQLite/artwork caches) to the rendered window.
//!
//! # gpui version
//!
//! `gpui` 0.3.0 on crates.io does not build on stable Rust: its `gpui-macros`
//! dependency calls the unstable `str::trim_prefix`, so the crate cannot be
//! compiled outside nightly. This crate uses the GPUI Community Edition fork,
//! published as `gpui-ce` (whose library is still `gpui`), which tracks the same
//! API and declares `rust-version = "1.95"`.

pub mod app;
pub mod components;
pub mod data;
pub mod runtime;
pub mod state;
pub mod theme;
pub mod views;
