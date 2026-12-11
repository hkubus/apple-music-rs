//! Linux D-Bus MPRIS2 integration (`org.mpris.MediaPlayer2`) for `apple-music-rs`.
//!
//! The crate exposes both MPRIS2 interfaces on
//! `/org/mpris/MediaPlayer2` and is deliberately decoupled from playback:
//!
//! ```text
//! MPRIS client ──► PlayerInterface / RootInterface ──► MprisCommand ──► app
//!                         ▲                                            │
//!                         └──── MprisShared ◄── EventBus ◄─────────────┘
//! ```
//!
//! Incoming D-Bus calls become [`MprisCommand`] values on an unbounded channel
//! that the application drains. Outgoing state comes from [`am_core::EventBus`]
//! and is republished as `PropertiesChanged` / `Seeked` signals.
//!
//! Nothing here requires a live session bus until [`MprisService::start`] is
//! called, so the whole event and metadata mapping is unit-testable headlessly.

pub mod command;
pub mod metadata;
pub mod service;
pub mod shutdown;
pub mod state;

#[cfg(test)]
mod tests;

pub use command::{CommandReceiver, CommandSender, MprisCommand, command_channel};
pub use metadata::{
    MPRIS_ART_URL, MPRIS_LENGTH, MPRIS_TRACK_ID, NO_TRACK_PATH, TRACK_PATH_PREFIX, TrackMetadata,
    XESAM_ALBUM, XESAM_ARTIST, XESAM_TITLE, artwork_uri, track_object_path,
};
pub use service::{
    BUS_NAME, DESKTOP_ENTRY, IDENTITY, MprisError, MprisService, MprisShared, OBJECT_PATH,
    PLAYER_INTERFACE, PlayerInterface, ROOT_INTERFACE, RootInterface,
};
pub use shutdown::{ShutdownSignal, cancel_on_shutdown_signal, wait_for_shutdown_signal};
pub use state::{LoopStatus, MprisState, StateDelta, playback_status_str};
