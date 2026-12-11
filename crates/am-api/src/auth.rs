use crate::error::{ApiError, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

/// Credentials required to authenticate requests to `api.music.apple.com`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenPair {
    /// Apple Music developer JWT (sent in `Authorization: Bearer <token>`).
    pub developer_token: String,
    /// Optional user token (sent in `Music-User-Token: <token>`). Required for
    /// `/v1/me/*` library, storefront, and personalization endpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_user_token: Option<String>,
}

impl TokenPair {
    pub fn new(
        developer_token: impl Into<String>,
        music_user_token: Option<impl Into<String>>,
    ) -> Self {
        Self {
            developer_token: developer_token.into(),
            music_user_token: music_user_token.map(Into::into),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.developer_token.trim().is_empty() {
            return Err(ApiError::Auth("developer token is empty".into()));
        }
        Ok(())
    }
}

/// Extensible authentication provider for [`crate::AppleMusicClient`].
///
/// Phase 1 ships [`StaticTokenProvider`] for personal-use tokens. Future
/// implementations can sign ES256 Apple Developer JWTs and refresh OAuth
/// `Music-User-Token`s automatically via [`AuthProvider::refresh`].
#[async_trait]
pub trait AuthProvider: Send + Sync {
    /// Return the current credentials to attach to outgoing requests.
    async fn tokens(&self) -> Result<TokenPair>;

    /// Attempt to refresh credentials after an HTTP 401 response.
    ///
    /// Returns `Err(ApiError::Unauthorized)` if refresh is unsupported or fails.
    async fn refresh(&self) -> Result<TokenPair> {
        Err(ApiError::Unauthorized)
    }
}

/// Simple personal-use [`AuthProvider`] backed by static (or manually updated) tokens.
pub struct StaticTokenProvider {
    tokens: RwLock<TokenPair>,
}

impl StaticTokenProvider {
    pub fn new(tokens: TokenPair) -> Self {
        Self {
            tokens: RwLock::new(tokens),
        }
    }

    /// Update the stored tokens in-place (e.g. after the user re-authenticates).
    pub async fn update(&self, tokens: TokenPair) {
        *self.tokens.write().await = tokens;
    }
}

#[async_trait]
impl AuthProvider for StaticTokenProvider {
    async fn tokens(&self) -> Result<TokenPair> {
        let tokens = self.tokens.read().await.clone();
        tokens.validate()?;
        Ok(tokens)
    }
}
