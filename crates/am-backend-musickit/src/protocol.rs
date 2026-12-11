//! Message protocol spoken between the Rust backend and the MusicKit JS helper page.
//!
//! Every message is a single JSON object on a WebSocket text frame, tagged by a
//! `type` field so both sides can dispatch with a plain `switch`:
//!
//! ```json
//! {"type":"play","track_id":"1440833098","storefront":"us","is_library":false}
//! {"type":"position","position_ms":42000}
//! ```
//!
//! Rust -> JS uses [`BackendCommand`]; JS -> Rust uses [`HelperEvent`].

use am_playback::{PlaybackEvent, TrackRef};
use serde::{Deserialize, Serialize};

/// Commands sent from Rust to the MusicKit JS helper page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BackendCommand {
    /// Provide MusicKit credentials and initialize the player.
    Configure {
        developer_token: String,
        music_user_token: String,
    },
    /// Start playing a catalog (`is_library = false`) or library song.
    Play {
        track_id: String,
        storefront: String,
        #[serde(default)]
        is_library: bool,
    },
    /// Pause the current track, keeping the playhead.
    Pause,
    /// Resume from the current playhead.
    Resume,
    /// Jump to an absolute position in the current track.
    Seek { position_ms: u64 },
    /// Set the player volume in the range `0.0..=1.0`.
    SetVolume { volume: f32 },
    /// Stop playback, release the player, and close the helper page.
    Shutdown,
}

impl BackendCommand {
    /// Build a [`BackendCommand::Play`] for `track`.
    pub fn play(track: &TrackRef) -> Self {
        Self::Play {
            track_id: track.track_id.clone(),
            storefront: track.storefront.clone(),
            is_library: track.is_library,
        }
    }

    /// Serialize to the JSON text frame sent to the helper page.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }

    /// Parse a JSON command (used by tests and by alternative helper builds).
    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }
}

/// Events sent from the MusicKit JS helper page to Rust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelperEvent {
    /// The helper page connected and is waiting for [`BackendCommand::Configure`].
    Ready,
    /// Audio playback started or resumed.
    Playing,
    /// Audio playback is paused.
    Paused,
    /// The player is loading, waiting for data, or stalled.
    Buffering,
    /// Periodic playhead update in milliseconds.
    Position { position_ms: u64 },
    /// The active track reached its natural end.
    TrackEnded,
    /// The helper reported an error (MusicKit, DRM, or network).
    Error { message: String },
}

impl HelperEvent {
    /// Parse an event received from the helper page.
    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }

    /// Serialize to the JSON text frame sent to Rust (used by tests and mock helpers).
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }

    /// Translate into the backend-agnostic [`PlaybackEvent`].
    ///
    /// [`HelperEvent::Ready`] is a transport-level signal handled by the backend
    /// itself and therefore has no [`PlaybackEvent`] counterpart.
    pub fn to_playback_event(&self) -> Option<PlaybackEvent> {
        match self {
            Self::Ready => None,
            Self::Playing => Some(PlaybackEvent::Playing),
            Self::Paused => Some(PlaybackEvent::Paused),
            Self::Buffering => Some(PlaybackEvent::Buffering),
            Self::Position { position_ms } => Some(PlaybackEvent::Position(*position_ms)),
            Self::TrackEnded => Some(PlaybackEvent::TrackEnded),
            Self::Error { message } => Some(PlaybackEvent::Error(message.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_command_uses_tagged_json_shape() {
        let json = BackendCommand::play(&TrackRef::catalog("1440833098", "us"))
            .to_json()
            .expect("serialize");
        assert_eq!(
            json,
            r#"{"type":"play","track_id":"1440833098","storefront":"us","is_library":false}"#
        );
    }

    #[test]
    fn library_play_command_sets_is_library() {
        let command = BackendCommand::play(&TrackRef::library("i.abc123", "pl"));
        let decoded = BackendCommand::from_json(&command.to_json().expect("serialize")).expect("parse");
        assert_eq!(decoded, command);
        assert!(matches!(decoded, BackendCommand::Play { is_library: true, .. }));
    }

    #[test]
    fn unit_commands_round_trip() {
        for command in [
            BackendCommand::Pause,
            BackendCommand::Resume,
            BackendCommand::Shutdown,
        ] {
            let json = command.to_json().expect("serialize");
            assert_eq!(BackendCommand::from_json(&json).expect("parse"), command);
        }
        assert_eq!(BackendCommand::Pause.to_json().expect("serialize"), r#"{"type":"pause"}"#);
    }

    #[test]
    fn structured_commands_round_trip() {
        let commands = [
            BackendCommand::Configure {
                developer_token: "dev".into(),
                music_user_token: "user".into(),
            },
            BackendCommand::Seek { position_ms: 42_000 },
            BackendCommand::SetVolume { volume: 0.65 },
        ];
        for command in commands {
            let json = command.to_json().expect("serialize");
            assert_eq!(BackendCommand::from_json(&json).expect("parse"), command);
        }
    }

    #[test]
    fn is_library_defaults_to_false_when_absent() {
        let command =
            BackendCommand::from_json(r#"{"type":"play","track_id":"1","storefront":"us"}"#)
                .expect("parse");
        assert!(matches!(
            command,
            BackendCommand::Play {
                is_library: false,
                ..
            }
        ));
    }

    #[test]
    fn all_helper_events_round_trip() {
        let events = [
            HelperEvent::Ready,
            HelperEvent::Playing,
            HelperEvent::Paused,
            HelperEvent::Buffering,
            HelperEvent::Position { position_ms: 1_500 },
            HelperEvent::TrackEnded,
            HelperEvent::Error {
                message: "boom".into(),
            },
        ];
        for event in events {
            let json = event.to_json().expect("serialize");
            assert_eq!(HelperEvent::from_json(&json).expect("parse"), event);
        }
    }

    #[test]
    fn helper_events_map_to_playback_events() {
        assert_eq!(HelperEvent::Ready.to_playback_event(), None);
        assert_eq!(
            HelperEvent::Playing.to_playback_event(),
            Some(PlaybackEvent::Playing)
        );
        assert_eq!(
            HelperEvent::Position { position_ms: 7 }.to_playback_event(),
            Some(PlaybackEvent::Position(7))
        );
        assert_eq!(
            HelperEvent::Error { message: "x".into() }.to_playback_event(),
            Some(PlaybackEvent::Error("x".into()))
        );
    }

    #[test]
    fn unknown_event_type_is_rejected() {
        assert!(HelperEvent::from_json(r#"{"type":"wat"}"#).is_err());
        assert!(HelperEvent::from_json("not json").is_err());
    }
}
