//! Application configuration, XDG path resolution, and extensible token storage.

use crate::error::{CoreError, Result};
use am_api::TokenPair;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Environment variable names for overriding personal-use tokens.
pub const ENV_DEVELOPER_TOKEN: &str = "AM_DEVELOPER_TOKEN";
pub const ENV_MUSIC_USER_TOKEN: &str = "AM_MUSIC_USER_TOKEN";

/// Resolved filesystem paths for config, tokens, SQLite database, and artwork cache.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// Resolve standard Linux XDG directories for `apple-music-rs`.
    pub fn resolve() -> Result<Self> {
        let proj = ProjectDirs::from("io", "apple-music-rs", "apple-music-rs")
            .ok_or_else(|| CoreError::Config("could not determine user home/XDG directories".into()))?;
        Ok(Self {
            config_dir: proj.config_dir().to_path_buf(),
            data_dir: proj.data_dir().to_path_buf(),
            cache_dir: proj.cache_dir().to_path_buf(),
        })
    }

    /// Construct isolated paths under a custom root directory (handy for tests).
    pub fn from_root(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn tokens_file(&self) -> PathBuf {
        self.config_dir.join("tokens.toml")
    }

    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("library.sqlite")
    }

    pub fn session_file(&self) -> PathBuf {
        self.data_dir.join("session.json")
    }

    pub fn artwork_dir(&self) -> PathBuf {
        self.cache_dir.join("artwork")
    }
}

/// Configured playback backend implementation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    /// Native Rust HLS/AAC/ALAC pipeline with in-process Widevine CDM bridge (`am-backend-cdm`).
    #[default]
    Cdm,
    /// Native Rust HLS/AAC/ALAC pipeline without CDM (`am-backend-native`).
    Native,
    /// Hidden Chromium + MusicKit JS bridge (`am-backend-musickit`).
    MusicKit,
    /// In-memory mock backend for offline/testing use (`am-backend-mock`).
    Mock,
}

/// Authentication strategy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMode {
    /// Personal-use developer token + `media-user-token` from a browser session.
    #[default]
    PersonalTokens,
    /// Future: Apple Developer ES256 JWT + OAuth Music-User-Token flow.
    DeveloperJwt,
}

/// Persistent application configuration stored in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Optional storefront override (e.g. `"us"`, `"pl"`). If unset, resolved via `/v1/me/storefront`.
    pub storefront: Option<String>,
    /// Selected playback backend.
    pub backend: BackendKind,
    /// Optional explicit path to `libwidevinecdm.so` for `am-backend-cdm`.
    pub cdm_path: Option<PathBuf>,
    /// Optional explicit path to system Chromium/Chrome binary for `am-backend-musickit`.
    pub chromium_path: Option<PathBuf>,
    /// Authentication mode.
    pub auth_mode: AuthMode,
    /// Default square pixel dimension for cached album artwork thumbnails.
    pub artwork_size: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            storefront: None,
            backend: BackendKind::Cdm,
            cdm_path: None,
            chromium_path: None,
            auth_mode: AuthMode::PersonalTokens,
            artwork_size: 300,
        }
    }
}

impl AppConfig {
    /// Load configuration from `path`, returning defaults if the file does not exist yet.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&raw)?;
        Ok(cfg)
    }

    /// Save configuration to `path`, creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(self)?;
        fs::write(path, encoded)?;
        Ok(())
    }
}

/// Extensible credential persistence abstraction.
///
/// Phase 1 provides [`FileTokenStore`] (restricted-permission `0600` file) and
/// [`EnvTokenStore`]. Future backends (such as Linux Secret Service via `oo7`)
/// can implement this same trait.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<TokenPair>>;
    fn save(&self, tokens: &TokenPair) -> Result<()>;
    fn clear(&self) -> Result<()>;
}

/// Stores personal-use tokens in a restricted-permission TOML file (`0600` on Unix).
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    path: PathBuf,
}

impl FileTokenStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl TokenStore for FileTokenStore {
    fn load(&self) -> Result<Option<TokenPair>> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&self.path)?;
        let tokens: TokenPair = toml::from_str(&raw)?;
        Ok(Some(tokens))
    }

    fn save(&self, tokens: &TokenPair) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
            set_dir_permissions_700(parent)?;
        }
        let encoded = toml::to_string_pretty(tokens)?;
        fs::write(&self.path, encoded)?;
        set_file_permissions_600(&self.path)?;
        Ok(())
    }

    fn clear(&self) -> Result<()> {
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

/// Read-only token provider backed by environment variables.
#[derive(Debug, Default, Clone, Copy)]
pub struct EnvTokenStore;

impl TokenStore for EnvTokenStore {
    fn load(&self) -> Result<Option<TokenPair>> {
        let Ok(dev) = std::env::var(ENV_DEVELOPER_TOKEN) else {
            return Ok(None);
        };
        if dev.trim().is_empty() {
            return Ok(None);
        }
        let user = std::env::var(ENV_MUSIC_USER_TOKEN)
            .ok()
            .filter(|s| !s.trim().is_empty());
        Ok(Some(TokenPair {
            developer_token: dev,
            music_user_token: user,
        }))
    }

    fn save(&self, _tokens: &TokenPair) -> Result<()> {
        Err(CoreError::Config(
            "cannot persist tokens into environment variables".into(),
        ))
    }

    fn clear(&self) -> Result<()> {
        Ok(())
    }
}

/// Checks environment variables first, falling back to a persistent [`TokenStore`].
pub struct ChainedTokenStore<S: TokenStore> {
    primary: S,
}

impl<S: TokenStore> ChainedTokenStore<S> {
    pub fn new(primary: S) -> Self {
        Self { primary }
    }
}

impl<S: TokenStore> TokenStore for ChainedTokenStore<S> {
    fn load(&self) -> Result<Option<TokenPair>> {
        if let Some(env_tokens) = EnvTokenStore.load()? {
            return Ok(Some(env_tokens));
        }
        self.primary.load()
    }

    fn save(&self, tokens: &TokenPair) -> Result<()> {
        self.primary.save(tokens)
    }

    fn clear(&self) -> Result<()> {
        self.primary.clear()
    }
}

#[cfg(unix)]
fn set_dir_permissions_700(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_dir_permissions_700(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_file_permissions_600(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_file_permissions_600(_path: &Path) -> Result<()> {
    Ok(())
}
