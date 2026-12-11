//! MPRIS mirror of the application playback state.
//!
//! [`MprisState`] is a plain, D-Bus-free snapshot of everything the MPRIS2
//! interfaces expose. Keeping it independent of `zbus` means the whole
//! event-to-property mapping is unit-testable without a session bus.

use crate::metadata::TrackMetadata;
use am_core::{AppEvent, PlaybackStatus, RepeatMode};
use am_playback::PlaybackEvent;
use std::str::FromStr;

/// Playback rate reported when the player does not support rate changes.
pub const DEFAULT_RATE: f64 = 1.0;

/// A position jump larger than this is treated as a seek and re-announced via
/// the `Seeked` signal.
pub const SEEK_THRESHOLD_US: i64 = 1_000_000;

/// MPRIS `LoopStatus` property values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoopStatus {
    #[default]
    None,
    Track,
    Playlist,
}

impl LoopStatus {
    /// Wire value as published on D-Bus.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Track => "Track",
            Self::Playlist => "Playlist",
        }
    }
}

impl FromStr for LoopStatus {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "None" => Ok(Self::None),
            "Track" => Ok(Self::Track),
            "Playlist" => Ok(Self::Playlist),
            _ => Err(()),
        }
    }
}

impl From<RepeatMode> for LoopStatus {
    fn from(mode: RepeatMode) -> Self {
        match mode {
            RepeatMode::Off => Self::None,
            RepeatMode::One => Self::Track,
            RepeatMode::All => Self::Playlist,
        }
    }
}

impl From<LoopStatus> for RepeatMode {
    fn from(status: LoopStatus) -> Self {
        match status {
            LoopStatus::None => Self::Off,
            LoopStatus::Track => Self::One,
            LoopStatus::Playlist => Self::All,
        }
    }
}

/// MPRIS `PlaybackStatus` wire value for a core playback status.
///
/// `Buffering` reports as `Playing` because MPRIS only knows three states and
/// the player is not paused while it buffers.
pub const fn playback_status_str(status: PlaybackStatus) -> &'static str {
    match status {
        PlaybackStatus::Playing | PlaybackStatus::Buffering => "Playing",
        PlaybackStatus::Paused => "Paused",
        PlaybackStatus::Stopped => "Stopped",
    }
}

/// Everything the MPRIS2 interfaces report, mirroring the application state.
#[derive(Debug, Clone, PartialEq)]
pub struct MprisState {
    pub status: PlaybackStatus,
    pub loop_status: LoopStatus,
    pub rate: f64,
    pub shuffle: bool,
    /// Output volume in the range `0.0..=1.0`.
    pub volume: f64,
    /// Current playback position in microseconds.
    pub position_us: i64,
    pub metadata: TrackMetadata,
}

impl Default for MprisState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            loop_status: LoopStatus::None,
            rate: DEFAULT_RATE,
            shuffle: false,
            volume: 1.0,
            position_us: 0,
            metadata: TrackMetadata::default(),
        }
    }
}

/// Which MPRIS properties changed, used to drive `PropertiesChanged` and
/// `Seeked` emission without spamming the bus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StateDelta {
    pub playback_status: bool,
    pub loop_status: bool,
    pub shuffle: bool,
    pub metadata: bool,
    pub volume: bool,
    /// Set when playback jumped; the `Seeked` signal must be emitted.
    pub seeked: bool,
}

impl StateDelta {
    /// Whether nothing observable changed.
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl MprisState {
    /// Mirror an application event, returning the properties that changed.
    pub fn apply(&mut self, event: &AppEvent) -> StateDelta {
        let mut delta = StateDelta::default();

        match event {
            AppEvent::Playback(playback) => match playback {
                PlaybackEvent::Playing => self.set_status(PlaybackStatus::Playing, &mut delta),
                PlaybackEvent::Paused => self.set_status(PlaybackStatus::Paused, &mut delta),
                PlaybackEvent::Buffering => self.set_status(PlaybackStatus::Buffering, &mut delta),
                PlaybackEvent::Position(position_ms) => self.set_position(*position_ms, &mut delta),
                PlaybackEvent::Buffered(_) => {}
                PlaybackEvent::TrackEnded => {
                    self.set_status(PlaybackStatus::Stopped, &mut delta);
                    self.position_us = 0;
                }
                // Errors are surfaced to the user elsewhere; MPRIS has no state for them.
                PlaybackEvent::Error(_) => {}
            },
            AppEvent::TrackChanged(item) => {
                self.metadata = item
                    .as_ref()
                    .map(TrackMetadata::from_queue_item)
                    .unwrap_or_default();
                self.position_us = 0;
                delta.metadata = true;
                delta.seeked = true;
                if item.is_none() {
                    self.set_status(PlaybackStatus::Stopped, &mut delta);
                }
            }
            AppEvent::VolumeChanged(volume) => {
                let volume = f64::from(*volume).clamp(0.0, 1.0);
                if (self.volume - volume).abs() > f64::EPSILON {
                    self.volume = volume;
                    delta.volume = true;
                }
            }
            AppEvent::RepeatModeChanged(mode) => {
                let loop_status = LoopStatus::from(*mode);
                if self.loop_status != loop_status {
                    self.loop_status = loop_status;
                    delta.loop_status = true;
                }
            }
            AppEvent::ShuffleChanged(enabled) => {
                if self.shuffle != *enabled {
                    self.shuffle = *enabled;
                    delta.shuffle = true;
                }
            }
            AppEvent::QueueChanged
            | AppEvent::QueueExhausted(_)
            | AppEvent::LibrarySynced
            | AppEvent::Error(_) => {}
        }

        delta
    }

    fn set_status(&mut self, status: PlaybackStatus, delta: &mut StateDelta) {
        if self.status != status {
            self.status = status;
            delta.playback_status = true;
        }
    }

    fn set_position(&mut self, position_ms: u64, delta: &mut StateDelta) {
        let position_us = (position_ms as i64).saturating_mul(1_000);
        if (position_us - self.position_us).abs() > SEEK_THRESHOLD_US {
            // A jump this large means the app seeked rather than progressed.
            delta.seeked = true;
        }
        self.position_us = position_us;
    }
}
