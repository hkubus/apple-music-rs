//! Widevine session lifecycle: request generation, license exchange, and the
//! decryption calls that follow.
//!
//! The CDM owns the session and every key inside it. This module only moves
//! messages between the CDM and a [`LicenseTransport`], then checks that the
//! CDM reports a usable key before handing out a decryptor.

use crate::cdm;
use crate::engine::{CdmEngine, SessionCallback, CALLBACK_TIMEOUT};
use crate::error::{CdmError, Result};
use std::sync::Arc;
use std::time::Duration;
use tracing::debug;

/// How long the whole license exchange may take, including server round trips.
const LICENSE_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);

/// Sends license requests to a license server and returns license responses.
///
/// Implementations must be cheap to share; requests arrive serially per
/// session.
#[async_trait::async_trait]
pub trait LicenseTransport: Send + Sync + std::fmt::Debug {
    /// Send `request` (the raw CDM license message) and return the raw
    /// license response for [`CdmEngine::update_session`].
    async fn license(&self, request: &[u8]) -> Result<Vec<u8>>;

    /// Send `request` alongside the originating `EXT-X-KEY` URI (when known).
    ///
    /// Transports that need the key URI in a JSON envelope (such as Apple
    /// Music's `acquireWebPlaybackLicense`) override this; raw transports
    /// inherit the default delegation to [`LicenseTransport::license`].
    async fn license_with_key_uri(
        &self,
        request: &[u8],
        _key_uri: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.license(request).await
    }
}

/// A live temporary session with at least one usable key.
///
/// Dropping the session closes it with the CDM; because the session type is
/// temporary, nothing is persisted anywhere.
pub struct WidevineSession {
    engine: Arc<CdmEngine>,
    session_id: String,
}

impl std::fmt::Debug for WidevineSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WidevineSession")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

impl WidevineSession {
    /// Create a session from `init_data` (a Widevine PSSH box), exchange the
    /// license request via `transport`, and wait for a usable key.
    pub async fn open(
        engine: Arc<CdmEngine>,
        init_data: &[u8],
        transport: &dyn LicenseTransport,
    ) -> Result<Self> {
        Self::open_with_key_uri(engine, init_data, None, transport).await
    }

    /// Same as [`WidevineSession::open`], forwarding the `EXT-X-KEY` URI to
    /// `transport` for license servers that require it in their request body.
    pub async fn open_with_key_uri(
        engine: Arc<CdmEngine>,
        init_data: &[u8],
        key_uri: Option<&str>,
        transport: &dyn LicenseTransport,
    ) -> Result<Self> {
        let session_id = engine.create_session(init_data)?;
        debug!(%session_id, "Widevine session created");

        let deadline = std::time::Instant::now() + LICENSE_EXCHANGE_TIMEOUT;
        loop {
            if engine.usable_key_count(&session_id) > 0 {
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err(CdmError::Timeout(format!(
                    "license exchange for session {session_id} did not yield a usable key"
                )));
            }

            let Some(callback) = engine.next_callback(CALLBACK_TIMEOUT) else {
                continue;
            };

            match callback {
                SessionCallback::Message {
                    session_id: sid,
                    message_type,
                    message,
                } if sid == session_id => {
                    if message_type == cdm::message_type::INDIVIDUALIZATION_REQUEST {
                        // Provisioning is not needed for temporary audio
                        // playback; answering it would require a separate
                        // endpoint. Skip and keep waiting for the license
                        // request.
                        debug!(%session_id, "skipping individualization request");
                        continue;
                    }
                    debug!(%session_id, bytes = message.len(), "requesting license");
                    let response = transport.license_with_key_uri(&message, key_uri).await?;
                    engine.update_session(&session_id, &response)?;
                }
                SessionCallback::Message { .. } => {}
                SessionCallback::KeysChange {
                    session_id: sid,
                    usable,
                    ..
                } if sid == session_id && usable == 0 => {
                    debug!(%session_id, "keys reported but none usable yet");
                }
                SessionCallback::KeysChange { .. } => {}
                SessionCallback::Closed { session_id: sid } if sid == session_id => {
                    return Err(CdmError::Cdm(format!(
                        "CDM closed session {session_id} before a key became usable"
                    )));
                }
                SessionCallback::Closed { .. } => {}
            }
        }

        debug!(%session_id, "Widevine session has a usable key");
        Ok(Self {
            engine,
            session_id,
        })
    }

    /// The CDM-assigned session id.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Decrypt one sample, returning the decrypted bytes.
    pub fn decrypt(&self, input: &cdm::InputBuffer2) -> Result<Vec<u8>> {
        self.engine.decrypt(input)
    }

    /// Explicitly close the session with the CDM. Also happens on drop.
    pub fn close(&self) {
        self.engine.close_session(&self.session_id);
    }
}

impl Drop for WidevineSession {
    fn drop(&mut self) {
        self.engine.close_session(&self.session_id);
    }
}
