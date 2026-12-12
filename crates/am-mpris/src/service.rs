//! `zbus` service implementation of the MPRIS2 D-Bus interfaces.
//!
//! Two interfaces are published on [`OBJECT_PATH`]:
//!
//! - `org.mpris.MediaPlayer2` (identity, `Raise`, `Quit`)
//! - `org.mpris.MediaPlayer2.Player` (transport, metadata, volume, seek)
//!
//! Every incoming call is translated into an [`MprisCommand`] on the command
//! channel; application state flows back through [`MprisShared`], which the
//! [`EventBus`] bridge keeps in sync and re-publishes as `PropertiesChanged` /
//! `Seeked` signals.

use crate::command::{CommandReceiver, CommandSender, MprisCommand, command_channel};
use crate::metadata::TrackMetadata;
use crate::state::{LoopStatus, MprisState, StateDelta, playback_status_str};
use am_core::{AppEvent, EventBus, PlaybackStatus};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};
use zbus::{Connection, Error as ZbusError};

/// Well-known MPRIS2 bus name owned by this process.
pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.apple_music_rs";
/// Object path holding both MPRIS2 interfaces.
pub const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
/// Root MPRIS2 interface name.
pub const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
/// Player MPRIS2 interface name.
pub const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
/// `Identity` reported to MPRIS clients.
pub const IDENTITY: &str = "Apple Music";
/// `DesktopEntry` reported to MPRIS clients.
pub const DESKTOP_ENTRY: &str = "apple-music-rs";

/// Errors raised while publishing the MPRIS2 service.
#[derive(Debug, thiserror::Error)]
pub enum MprisError {
    /// D-Bus connection or object-server failure.
    #[error("MPRIS2 D-Bus error: {0}")]
    Dbus(#[from] ZbusError),

    /// The command receiver was already handed out.
    #[error("MPRIS2 command receiver was already taken")]
    CommandsAlreadyTaken,
}

/// Playback state mirrored to D-Bus, shared by the interfaces and the bridge.
pub struct MprisShared {
    state: RwLock<MprisState>,
    commands: CommandSender,
}

impl MprisShared {
    /// Create the shared state around an existing command channel.
    pub fn new(commands: CommandSender) -> Arc<Self> {
        Arc::new(Self {
            state: RwLock::new(MprisState::default()),
            commands,
        })
    }

    /// Current MPRIS snapshot.
    pub fn snapshot(&self) -> MprisState {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Current playback status.
    pub fn status(&self) -> PlaybackStatus {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .status
    }

    /// Current repeat mode mapping.
    pub fn loop_status(&self) -> LoopStatus {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .loop_status
    }

    /// Current output volume.
    pub fn volume(&self) -> f64 {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .volume
    }

    /// Current shuffle flag.
    pub fn shuffle(&self) -> bool {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .shuffle
    }

    /// Current position in microseconds.
    pub fn position_us(&self) -> i64 {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .position_us
    }

    /// Current `Metadata` map.
    pub fn metadata_map(&self) -> HashMap<String, Value<'static>> {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .metadata
            .to_value_map()
    }

    /// Mirror an application event and report which properties changed.
    pub fn apply_event(&self, event: &AppEvent) -> StateDelta {
        self.state
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .apply(event)
    }

    /// Forward a command, logging when the application side is gone.
    fn send(&self, command: MprisCommand) {
        if self.commands.send(command).is_err() {
            warn!(?command, "MPRIS2 command channel closed; command dropped");
        }
    }

    pub fn play(&self) {
        self.send(MprisCommand::Play);
    }

    pub fn pause(&self) {
        self.send(MprisCommand::Pause);
    }

    pub fn play_pause(&self) {
        self.send(MprisCommand::PlayPause);
    }

    pub fn stop(&self) {
        self.send(MprisCommand::Stop);
    }

    pub fn next(&self) {
        self.send(MprisCommand::Next);
    }

    pub fn previous(&self) {
        self.send(MprisCommand::Previous);
    }

    pub fn raise(&self) {
        self.send(MprisCommand::Raise);
    }

    pub fn quit(&self) {
        self.send(MprisCommand::Quit);
    }

    /// Seek by `offset_us` microseconds, returning the resulting position.
    pub fn seek_offset(&self, offset_us: i64) -> i64 {
        self.send(MprisCommand::SeekOffsetUs(offset_us));

        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let position_us =
            clamp_position(state.position_us.saturating_add(offset_us), &state.metadata);
        state.position_us = position_us;
        position_us
    }

    /// Seek to an absolute position, returning it when the request was accepted.
    ///
    /// Per the MPRIS2 specification the call is ignored when `track_id` is not
    /// the currently playing track or the position is out of range.
    pub fn set_position(&self, track_id: &str, position_us: i64) -> Option<i64> {
        if position_us < 0 {
            debug!(position_us, "ignoring MPRIS2 SetPosition outside the track");
            return None;
        }

        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if state.metadata.track_path() != track_id {
            debug!(
                track_id,
                "ignoring MPRIS2 SetPosition for an inactive track"
            );
            return None;
        }

        let position_us = clamp_position(position_us, &state.metadata);
        state.position_us = position_us;
        drop(state);

        self.send(MprisCommand::SetPositionUs(position_us as u64));
        Some(position_us)
    }

    /// Set the output volume, using the MPRIS `0.0..=1.0` range.
    pub fn set_volume(&self, volume: f64) -> bool {
        if !volume.is_finite() {
            return false;
        }
        let volume = volume.clamp(0.0, 1.0);
        {
            let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
            if (state.volume - volume).abs() <= f64::EPSILON {
                return false;
            }
            state.volume = volume;
        }

        self.send(MprisCommand::SetVolume(volume));
        true
    }

    /// Set the repeat mode from an MPRIS `LoopStatus` value.
    pub fn set_loop_status(&self, status: LoopStatus) -> bool {
        {
            let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
            if state.loop_status == status {
                return false;
            }
            state.loop_status = status;
        }

        self.send(MprisCommand::SetLoopStatus(status.into()));
        true
    }

    /// Toggle shuffle playback.
    pub fn set_shuffle(&self, enabled: bool) -> bool {
        {
            let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
            if state.shuffle == enabled {
                return false;
            }
            state.shuffle = enabled;
        }

        self.send(MprisCommand::SetShuffle(enabled));
        true
    }
}

fn clamp_position(position_us: i64, metadata: &TrackMetadata) -> i64 {
    let position_us = position_us.max(0);
    match metadata.length_us {
        Some(length_us) if length_us > 0 => position_us.min(length_us),
        _ => position_us,
    }
}

/// `org.mpris.MediaPlayer2` root interface.
pub struct RootInterface {
    shared: Arc<MprisShared>,
}

impl RootInterface {
    pub fn new(shared: Arc<MprisShared>) -> Self {
        Self { shared }
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl RootInterface {
    /// Whether the player can be quit with `Quit`.
    #[zbus(property)]
    pub fn can_quit(&self) -> bool {
        true
    }

    /// Whether the player can be raised with `Raise`.
    #[zbus(property)]
    pub fn can_raise(&self) -> bool {
        true
    }

    /// Whether a `TrackList` interface is exposed; it is not.
    #[zbus(property)]
    pub fn has_track_list(&self) -> bool {
        false
    }

    /// Human readable player name.
    #[zbus(property)]
    pub fn identity(&self) -> &'static str {
        IDENTITY
    }

    /// Desktop entry basename for icon and app lookup.
    #[zbus(property)]
    pub fn desktop_entry(&self) -> &'static str {
        DESKTOP_ENTRY
    }

    /// URI schemes accepted by `OpenUri`; unsupported.
    #[zbus(property)]
    pub fn supported_uri_schemes(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// MIME types accepted by `OpenUri`; unsupported.
    #[zbus(property)]
    pub fn supported_mime_types(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// Bring the player window to the foreground.
    #[zbus(name = "Raise")]
    pub async fn raise(&self) {
        self.shared.raise();
    }

    /// Quit the player.
    #[zbus(name = "Quit")]
    pub async fn quit(&self) {
        self.shared.quit();
    }
}

/// `org.mpris.MediaPlayer2.Player` transport interface.
pub struct PlayerInterface {
    shared: Arc<MprisShared>,
}

impl PlayerInterface {
    pub fn new(shared: Arc<MprisShared>) -> Self {
        Self { shared }
    }

    /// Emit `Seeked`, downgrading a failure to a warning.
    async fn emit_seeked(emitter: &SignalEmitter<'_>, position_us: i64) {
        if let Err(error) = Self::seeked(emitter, position_us).await {
            warn!(%error, "failed to emit MPRIS2 Seeked signal");
        }
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerInterface {
    /// Skip to the next track.
    pub async fn next(&self) {
        self.shared.next();
    }

    /// Skip to the previous track.
    pub async fn previous(&self) {
        self.shared.previous();
    }

    /// Pause playback.
    pub async fn pause(&self) {
        self.shared.pause();
    }

    /// Toggle between playing and paused.
    #[zbus(name = "PlayPause")]
    pub async fn play_pause(&self) {
        self.shared.play_pause();
    }

    /// Stop playback and reset the position.
    pub async fn stop(&self) {
        self.shared.stop();
    }

    /// Start or resume playback.
    pub async fn play(&self) {
        self.shared.play();
    }

    /// Seek by a relative offset in microseconds.
    pub async fn seek(&self, offset_us: i64, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let position_us = self.shared.seek_offset(offset_us);
        Self::emit_seeked(&emitter, position_us).await;
    }

    /// Seek to an absolute position in microseconds.
    #[zbus(name = "SetPosition")]
    pub async fn set_position(
        &self,
        track_id: ObjectPath<'_>,
        position_us: i64,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let Some(position_us) = self.shared.set_position(&track_id, position_us) else {
            return;
        };
        Self::emit_seeked(&emitter, position_us).await;
    }

    /// Emitted when the playback position jumps.
    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position_us: i64) -> zbus::Result<()>;

    /// `Playing`, `Paused` or `Stopped`.
    #[zbus(property)]
    pub fn playback_status(&self) -> &'static str {
        playback_status_str(self.shared.status())
    }

    /// `None`, `Track` or `Playlist`.
    #[zbus(property)]
    pub fn loop_status(&self) -> &'static str {
        self.shared.loop_status().as_str()
    }

    /// Change the repeat mode; unknown values are ignored.
    #[zbus(property)]
    pub fn set_loop_status(&self, loop_status: String) {
        if let Ok(loop_status) = loop_status.parse::<LoopStatus>() {
            self.shared.set_loop_status(loop_status);
        } else {
            warn!(loop_status, "ignoring unknown MPRIS2 LoopStatus value");
        }
    }

    /// Playback rate; fixed at `1.0`.
    #[zbus(property)]
    pub fn rate(&self) -> f64 {
        self.shared.snapshot().rate
    }

    /// Whether shuffle playback is enabled.
    #[zbus(property)]
    pub fn shuffle(&self) -> bool {
        self.shared.shuffle()
    }

    /// Toggle shuffle playback.
    #[zbus(property)]
    pub fn set_shuffle(&self, shuffle: bool) {
        self.shared.set_shuffle(shuffle);
    }

    /// Track metadata as an `a{sv}` map.
    #[zbus(property)]
    pub fn metadata(&self) -> HashMap<String, Value<'static>> {
        self.shared.metadata_map()
    }

    /// Output volume in the range `0.0..=1.0`.
    #[zbus(property)]
    pub fn volume(&self) -> f64 {
        self.shared.volume()
    }

    /// Change the output volume.
    #[zbus(property)]
    pub fn set_volume(&self, volume: f64) {
        self.shared.set_volume(volume);
    }

    /// Current position in microseconds; polled, never signalled.
    #[zbus(property(emits_changed_signal = "false"))]
    pub fn position(&self) -> i64 {
        self.shared.position_us()
    }

    /// Lowest supported playback rate.
    #[zbus(property)]
    pub fn minimum_rate(&self) -> f64 {
        crate::state::DEFAULT_RATE
    }

    /// Highest supported playback rate.
    #[zbus(property)]
    pub fn maximum_rate(&self) -> f64 {
        crate::state::DEFAULT_RATE
    }

    /// Whether `Next` is meaningful.
    #[zbus(property)]
    pub fn can_go_next(&self) -> bool {
        true
    }

    /// Whether `Previous` is meaningful.
    #[zbus(property)]
    pub fn can_go_previous(&self) -> bool {
        true
    }

    /// Whether `Play` is meaningful.
    #[zbus(property)]
    pub fn can_play(&self) -> bool {
        true
    }

    /// Whether `Pause` is meaningful.
    #[zbus(property)]
    pub fn can_pause(&self) -> bool {
        true
    }

    /// Whether `Seek` is meaningful.
    #[zbus(property)]
    pub fn can_seek(&self) -> bool {
        true
    }

    /// Whether the player exposes any control at all.
    #[zbus(property)]
    pub fn can_control(&self) -> bool {
        true
    }
}

/// A running MPRIS2 service.
pub struct MprisService {
    connection: Connection,
    shared: Arc<MprisShared>,
    command_rx: Mutex<Option<CommandReceiver>>,
    shutdown: CancellationToken,
    bridge: Mutex<Option<JoinHandle<()>>>,
}

impl MprisService {
    /// Publish the MPRIS2 interfaces on the session bus and start the
    /// [`EventBus`] bridge.
    ///
    /// The returned service owns the [`MprisCommand`] receiver; take it with
    /// [`MprisService::take_commands`] to drive playback.
    pub async fn start(bus: EventBus) -> Result<Self, MprisError> {
        let (commands, command_rx) = command_channel();
        let shared = MprisShared::new(commands);

        let connection = Connection::session().await?;

        connection
            .object_server()
            .at(OBJECT_PATH, RootInterface::new(Arc::clone(&shared)))
            .await?;
        connection
            .object_server()
            .at(OBJECT_PATH, PlayerInterface::new(Arc::clone(&shared)))
            .await?;

        let flags = zbus::fdo::RequestNameFlags::ReplaceExisting
            | zbus::fdo::RequestNameFlags::AllowReplacement
            | zbus::fdo::RequestNameFlags::DoNotQueue;
        connection.request_name_with_flags(BUS_NAME, flags).await?;

        let shutdown = CancellationToken::new();
        let bridge = tokio::spawn(run_bridge(
            connection.clone(),
            Arc::clone(&shared),
            bus,
            shutdown.clone(),
        ));

        debug!(bus_name = BUS_NAME, "MPRIS2 service published");

        Ok(Self {
            connection,
            shared,
            command_rx: Mutex::new(Some(command_rx)),
            shutdown,
            bridge: Mutex::new(Some(bridge)),
        })
    }

    /// Shared MPRIS state, useful for pushing local state changes.
    pub fn shared(&self) -> &Arc<MprisShared> {
        &self.shared
    }

    /// Take the command receiver; only the first call succeeds.
    pub fn take_commands(&self) -> Result<CommandReceiver, MprisError> {
        self.command_rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(MprisError::CommandsAlreadyTaken)
    }

    /// Cloneable cancellation token for callers that want to stop the service.
    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }

    /// Stop the event bridge and release the bus name.
    pub async fn shutdown(&self) {
        self.shutdown.cancel();
        let bridge = self
            .bridge
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(bridge) = bridge {
            let _ = bridge.await;
        }
        if let Err(error) = self.connection.release_name(BUS_NAME).await {
            debug!(%error, "failed to release MPRIS2 bus name");
        }
    }
}

impl Drop for MprisService {
    fn drop(&mut self) {
        // Never leave the bridge task running once the service is gone.
        self.shutdown.cancel();
        if let Some(bridge) = self
            .bridge
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            bridge.abort();
        }
    }
}

/// Keep [`MprisShared`] in sync with the application and republish changes.
async fn run_bridge(
    connection: Connection,
    shared: Arc<MprisShared>,
    bus: EventBus,
    shutdown: CancellationToken,
) {
    let mut events = bus.subscribe();

    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            received = events.recv() => match received {
                Ok(event) => {
                    let delta = shared.apply_event(&event);
                    if delta.is_empty() {
                        continue;
                    }
                    if let Err(error) = emit_changes(&connection, &delta, shared.position_us()).await {
                        warn!(%error, "failed to emit MPRIS2 property change");
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    warn!(skipped, "MPRIS2 bridge lagged behind the event bus");
                }
                Err(RecvError::Closed) => break,
            },
        }
    }

    debug!("MPRIS2 event bridge stopped");
}

/// Emit `PropertiesChanged` for changed properties and `Seeked` for seeks.
async fn emit_changes(
    connection: &Connection,
    delta: &StateDelta,
    position_us: i64,
) -> zbus::Result<()> {
    let iface_ref = connection
        .object_server()
        .interface::<_, PlayerInterface>(OBJECT_PATH)
        .await?;
    let player = iface_ref.get().await;
    let emitter = iface_ref.signal_emitter();

    if delta.playback_status {
        player.playback_status_changed(emitter).await?;
    }
    if delta.loop_status {
        player.loop_status_changed(emitter).await?;
    }
    if delta.shuffle {
        player.shuffle_changed(emitter).await?;
    }
    if delta.metadata {
        player.metadata_changed(emitter).await?;
    }
    if delta.volume {
        player.volume_changed(emitter).await?;
    }
    if delta.seeked {
        PlayerInterface::seeked(emitter, position_us).await?;
    }

    Ok(())
}

impl std::fmt::Debug for MprisService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MprisService")
            .field("bus_name", &BUS_NAME)
            .field("object_path", &OBJECT_PATH)
            .finish()
    }
}
