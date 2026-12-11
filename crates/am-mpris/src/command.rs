//! Commands emitted by MPRIS2 clients and forwarded to the application.
//!
//! `am-mpris` never talks to the playback layer directly: every D-Bus method or
//! property write becomes an [`MprisCommand`] on an unbounded channel that the
//! application drains and applies to its playback controller and queue.

use am_core::RepeatMode;
use tokio::sync::mpsc;

/// A control request originating from a D-Bus client (media keys, desktop
/// widgets, `playerctl`, lock screen, ...).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MprisCommand {
    /// Start or resume playback (`Play`).
    Play,
    /// Pause playback (`Pause`).
    Pause,
    /// Toggle between playing and paused (`PlayPause`).
    PlayPause,
    /// Stop playback and reset the position (`Stop`).
    Stop,
    /// Advance to the next queue item (`Next`).
    Next,
    /// Go back to the previous queue item (`Previous`).
    Previous,
    /// Seek by a relative offset in microseconds (`Seek`).
    SeekOffsetUs(i64),
    /// Seek to an absolute position in microseconds (`SetPosition`).
    SetPositionUs(u64),
    /// Set the output volume in the range `0.0..=1.0`.
    SetVolume(f64),
    /// Change the repeat mode (`LoopStatus`).
    SetLoopStatus(RepeatMode),
    /// Toggle shuffle (`Shuffle`).
    SetShuffle(bool),
    /// Bring the player window to the foreground (`Raise`).
    Raise,
    /// Quit the player (`Quit`).
    Quit,
}

/// Sending half of the MPRIS command channel.
pub type CommandSender = mpsc::UnboundedSender<MprisCommand>;

/// Receiving half of the MPRIS command channel.
pub type CommandReceiver = mpsc::UnboundedReceiver<MprisCommand>;

/// Create an unbounded MPRIS command channel.
pub fn command_channel() -> (CommandSender, CommandReceiver) {
    mpsc::unbounded_channel()
}
