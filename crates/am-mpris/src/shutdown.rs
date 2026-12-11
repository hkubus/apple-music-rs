//! Graceful shutdown helpers.
//!
//! The MPRIS bridge is cancelled cooperatively through a
//! [`CancellationToken`] so that `SIGINT`/`SIGTERM` handling can tear the
//! service down without orphaning the managed browser helper.

use tokio_util::sync::CancellationToken;

/// Signal that requested the shutdown, for logging and exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownSignal {
    Interrupt,
    Terminate,
}

impl ShutdownSignal {
    /// Process exit code conventionally associated with the signal.
    pub const fn exit_code(self) -> i32 {
        match self {
            Self::Interrupt => 130,
            Self::Terminate => 143,
        }
    }
}

/// Resolve once the process receives `SIGINT` or `SIGTERM`.
///
/// On non-Unix targets this falls back to Ctrl-C handling.
#[cfg(unix)]
pub async fn wait_for_shutdown_signal() -> std::io::Result<ShutdownSignal> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;

    let signal = tokio::select! {
        _ = interrupt.recv() => ShutdownSignal::Interrupt,
        _ = terminate.recv() => ShutdownSignal::Terminate,
    };

    Ok(signal)
}

/// Resolve once the process receives Ctrl-C.
#[cfg(not(unix))]
pub async fn wait_for_shutdown_signal() -> std::io::Result<ShutdownSignal> {
    tokio::signal::ctrl_c().await?;
    Ok(ShutdownSignal::Interrupt)
}

/// Cancel `token` when the process receives `SIGINT` or `SIGTERM`.
///
/// The returned task completes with the received signal.
pub fn cancel_on_shutdown_signal(
    token: CancellationToken,
) -> tokio::task::JoinHandle<std::io::Result<ShutdownSignal>> {
    tokio::spawn(async move {
        let signal = wait_for_shutdown_signal().await;
        token.cancel();
        signal
    })
}
