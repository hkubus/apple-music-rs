use am_api::{AppleMusicClient, SearchType, TokenPair, fetch_web_developer_token};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
use am_backend_cdm::{CdmEngine, WidevineCdmFactory, apple_playback_pair};
use am_backend_native::{Fetcher, NativeBackend};
use am_core::{AppConfig, AppPaths, ChainedTokenStore, FileTokenStore, LibraryCache, TokenStore};
use am_playback::{PlaybackBackend, PlaybackEvent, TrackRef};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "am",
    version,
    about = "Native Rust Apple Music client for Linux (Material 3 Expressive gpui GUI + CLI)"
)]
struct Cli {
    /// Omit to launch the GUI.
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Manage personal-use Apple Music tokens
    Auth {
        #[command(subcommand)]
        action: AuthAction,
    },
    /// Resolve and display the authenticated user's storefront
    Storefront,
    /// Search the Apple Music catalog
    Search {
        /// Search query string
        query: String,
        /// Storefront override (defaults to config or `/v1/me/storefront`)
        #[arg(long)]
        storefront: Option<String>,
        /// Resource types to search (comma-separated: songs,albums,artists,playlists)
        #[arg(long, value_delimiter = ',', default_value = "songs,albums")]
        types: Vec<CliSearchType>,
        /// Maximum results per resource type
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Browse or sync the user's Apple Music library (backed by local SQLite cache)
    Library {
        /// Library section to display
        #[arg(value_enum, default_value_t = LibrarySection::Songs)]
        section: LibrarySection,
        /// Fetch fresh data from api.music.apple.com and update the SQLite cache
        #[arg(long)]
        sync: bool,
        /// Maximum items to display
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    /// Play a catalog or library track natively via the Widevine CDM bridge
    Play {
        /// Apple Music track ID (e.g. "1440833098" or a library ID "i.xxx")
        track_id: String,
        /// Treat `track_id` as a user library song rather than a catalog song
        #[arg(long)]
        library: bool,
        /// Storefront code (defaults to config or "us")
        #[arg(long)]
        storefront: Option<String>,
        /// Explicit path to libwidevinecdm.so (auto-discovered when omitted)
        #[arg(long, env = "AM_CDM_PATH")]
        cdm_path: Option<PathBuf>,
        /// Output volume (0.0 to 1.0)
        #[arg(long, default_value_t = 1.0)]
        volume: f32,
    },
    /// Launch the Material 3 Expressive gpui GUI (default when no subcommand is given)
    Gui,
}

#[derive(Debug, Subcommand)]
enum AuthAction {
    /// Show token storage status and paths
    Status,
    /// Save personal-use tokens to the restricted-permission (0600) config file.
    /// If `--developer-token` is omitted, the public web developer JWT is
    /// fetched automatically from music.apple.com.
    Set {
        #[arg(long, env = "AM_DEVELOPER_TOKEN")]
        developer_token: Option<String>,
        #[arg(long, env = "AM_MUSIC_USER_TOKEN")]
        music_user_token: Option<String>,
    },
    /// Fetch Apple Music's public web developer JWT from music.apple.com and save it
    FetchDevToken,
    /// Remove stored personal-use tokens
    Clear,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSearchType {
    Songs,
    Albums,
    Artists,
    Playlists,
}

impl From<CliSearchType> for SearchType {
    fn from(value: CliSearchType) -> Self {
        match value {
            CliSearchType::Songs => SearchType::Songs,
            CliSearchType::Albums => SearchType::Albums,
            CliSearchType::Artists => SearchType::Artists,
            CliSearchType::Playlists => SearchType::Playlists,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LibrarySection {
    Songs,
    Albums,
    Artists,
    Playlists,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();

    // The GUI owns the process event loop, so it runs outside the Tokio runtime.
    match cli.command {
        None | Some(Commands::Gui) => am_ui::app::run_gui(),
        Some(command) => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .context("failed to start the async runtime")?;
            runtime.block_on(run_command(command))
        }
    }
}

async fn run_command(command: Commands) -> Result<()> {
    let paths = AppPaths::resolve()?;
    let config = AppConfig::load(&paths.config_file())?;
    let token_store = ChainedTokenStore::new(FileTokenStore::new(paths.tokens_file()));

    match command {
        Commands::Auth { action } => handle_auth(action, &paths, &token_store, &config).await?,
        Commands::Storefront => {
            let client = build_client(&token_store)?;
            let sf = client.get_user_storefront().await?;
            println!(
                "Storefront: {} ({}) [lang: {}]",
                sf.id, sf.attributes.name, sf.attributes.default_language_tag
            );
        }
        Commands::Search {
            query,
            storefront,
            types,
            limit,
        } => {
            let client = build_client(&token_store)?;
            let sf = resolve_storefront(&client, storefront.as_deref(), &config).await?;
            let api_types: Vec<SearchType> = types.into_iter().map(Into::into).collect();
            let results = client
                .search_catalog(&sf, &query, &api_types, Some(limit), None)
                .await?;

            if let Some(songs) = results.songs {
                println!("== Songs ({}) ==", songs.data.len());
                for song in songs.data {
                    println!(
                        "  [{}] {} — {} ({})",
                        song.id,
                        song.attributes.name,
                        song.attributes.artist_name,
                        song.attributes.album_name
                    );
                }
            }
            if let Some(albums) = results.albums {
                println!("== Albums ({}) ==", albums.data.len());
                for album in albums.data {
                    println!(
                        "  [{}] {} — {}",
                        album.id, album.attributes.name, album.attributes.artist_name
                    );
                }
            }
            if let Some(artists) = results.artists {
                println!("== Artists ({}) ==", artists.data.len());
                for artist in artists.data {
                    println!("  [{}] {}", artist.id, artist.attributes.name);
                }
            }
            if let Some(playlists) = results.playlists {
                println!("== Playlists ({}) ==", playlists.data.len());
                for pl in playlists.data {
                    let curator = pl.attributes.curator_name.as_deref().unwrap_or("Unknown");
                    println!("  [{}] {} (by {})", pl.id, pl.attributes.name, curator);
                }
            }
        }
        Commands::Library {
            section,
            sync,
            limit,
        } => {
            let mut cache = LibraryCache::open(&paths.database_file())?;

            if sync {
                let client = build_client(&token_store)?;
                match section {
                    LibrarySection::Songs => {
                        let resp = client.get_library_songs(Some(limit as u32), None).await?;
                        let n = cache.upsert_songs(&resp.data)?;
                        println!("Synced {n} library songs to cache.");
                    }
                    LibrarySection::Albums => {
                        let resp = client.get_library_albums(Some(limit as u32), None).await?;
                        let n = cache.upsert_albums(&resp.data)?;
                        println!("Synced {n} library albums to cache.");
                    }
                    LibrarySection::Artists => {
                        let resp = client.get_library_artists(Some(limit as u32), None).await?;
                        let n = cache.upsert_artists(&resp.data)?;
                        println!("Synced {n} library artists to cache.");
                    }
                    LibrarySection::Playlists => {
                        let resp = client
                            .get_library_playlists(Some(limit as u32), None)
                            .await?;
                        let n = cache.upsert_playlists(&resp.data)?;
                        println!("Synced {n} library playlists to cache.");
                    }
                }
            }

            let stats = cache.stats()?;
            match section {
                LibrarySection::Songs => {
                    let songs = cache.list_songs(limit, 0)?;
                    println!("Library Songs (cached total: {}):", stats.songs);
                    for song in songs {
                        println!(
                            "  [{}] {} — {} ({})",
                            song.id,
                            song.attributes.name,
                            song.attributes.artist_name,
                            song.attributes.album_name
                        );
                    }
                }
                LibrarySection::Albums => {
                    let albums = cache.list_albums(limit, 0)?;
                    println!("Library Albums (cached total: {}):", stats.albums);
                    for album in albums {
                        println!(
                            "  [{}] {} — {}",
                            album.id, album.attributes.name, album.attributes.artist_name
                        );
                    }
                }
                LibrarySection::Artists => {
                    let artists = cache.list_artists(limit, 0)?;
                    println!("Library Artists (cached total: {}):", stats.artists);
                    for artist in artists {
                        println!("  [{}] {}", artist.id, artist.attributes.name);
                    }
                }
                LibrarySection::Playlists => {
                    let playlists = cache.list_playlists(limit, 0)?;
                    println!("Library Playlists (cached total: {}):", stats.playlists);
                    for pl in playlists {
                        println!("  [{}] {}", pl.id, pl.attributes.name);
                    }
                }
            }
        }
        Commands::Play {
            track_id,
            library,
            storefront,
            cdm_path,
            volume,
        } => {
            handle_play(
                &track_id,
                library,
                storefront.as_deref().or(config.storefront.as_deref()),
                // Fall back to the configured CDM so `am play` works without flags.
                cdm_path.or_else(|| config.cdm_path.clone()),
                volume,
                &token_store,
            )
            .await?;
        }
        // Handled in `main` before the runtime is created.
        Commands::Gui => {}
    }

    Ok(())
}

async fn handle_play(
    track_id: &str,
    is_library: bool,
    storefront: Option<&str>,
    cdm_path: Option<PathBuf>,
    volume: f32,
    store: &ChainedTokenStore<FileTokenStore>,
) -> Result<()> {
    let tokens = store.load()?.context(
        "no Apple Music tokens configured; run `am auth set --music-user-token <USER_TOKEN>`",
    )?;
    let music_user_token = tokens.music_user_token.context(
        "Music-User-Token is required for playback; run `am auth set --music-user-token <USER_TOKEN>`",
    )?;
    let developer_token = if tokens.developer_token.trim().is_empty() {
        println!("Fetching public Apple Music web developer token…");
        fetch_web_developer_token().await?
    } else {
        tokens.developer_token
    };

    let sf = storefront.unwrap_or("us");
    let track = if is_library {
        TrackRef::library(track_id, sf)
    } else {
        TrackRef::catalog(track_id, sf)
    };

    let (resolver, license_client) = apple_playback_pair(developer_token, music_user_token);
    let factory = WidevineCdmFactory::new(cdm_path, Arc::new(license_client));
    let fetcher = Fetcher::new().with_drm_provider(Arc::new(factory));

    let backend = NativeBackend::builder()
        .resolver(resolver)
        .fetcher(fetcher)
        .build();

    backend
        .set_volume(volume.clamp(0.0, 1.0))
        .await
        .context("failed to set initial volume")?;

    let mut events = backend.events();
    println!("Resolving & starting playback for {track_id} (Ctrl+C to stop)…");
    backend
        .play(track)
        .await
        .context("failed to start playback")?;

    let mut last_sec = u64::MAX;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                println!("\nStopping playback…");
                break;
            }
            event = events.recv() => {
                match event {
                    Ok(PlaybackEvent::Buffering) => println!("Buffering…"),
                    Ok(PlaybackEvent::Playing) => println!("Playing."),
                    Ok(PlaybackEvent::Paused) => println!("Paused."),
                    Ok(PlaybackEvent::Position(ms)) => {
                        let sec = ms / 1000;
                        if sec != last_sec {
                            last_sec = sec;
                            print!("\rPosition: {:02}:{:02} ", sec / 60, sec % 60);
                            use std::io::Write;
                            let _ = std::io::stdout().flush();
                        }
                    }
                    Ok(PlaybackEvent::Buffered(_)) => {}
                    Ok(PlaybackEvent::TrackEnded) => {
                        println!("\nTrack ended.");
                        break;
                    }
                    Ok(PlaybackEvent::Error(err)) => {
                        eprintln!("\nPlayback error: {err}");
                        backend.shutdown().await?;
                        bail!("playback failed: {err}");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    backend.shutdown().await?;
    Ok(())
}

async fn handle_auth(
    action: AuthAction,
    paths: &AppPaths,
    store: &ChainedTokenStore<FileTokenStore>,
    config: &AppConfig,
) -> Result<()> {
    match action {
        AuthAction::Status => {
            println!("Config file: {}", paths.config_file().display());
            println!("Tokens file: {}", paths.tokens_file().display());
            println!("SQLite DB:   {}", paths.database_file().display());
            println!("Backend:     {:?}", config.backend);
            println!("CDM path:    {}", describe_cdm(config));
            match store.load()? {
                Some(tokens) => {
                    println!(
                        "Developer token: configured ({} chars)",
                        tokens.developer_token.len()
                    );
                    println!(
                        "Music-User-Token: {}",
                        tokens
                            .music_user_token
                            .as_ref()
                            .map(|t| format!("configured ({} chars)", t.len()))
                            .unwrap_or_else(|| "not set".into())
                    );
                }
                None => println!(
                    "No tokens configured. Run `am auth set --music-user-token <USER_TOKEN>` (developer token is fetched automatically)."
                ),
            }
        }
        AuthAction::Set {
            developer_token,
            music_user_token,
        } => {
            let existing = store.load().ok().flatten();
            let dev_token = match developer_token {
                Some(tok) if !tok.trim().is_empty() => tok,
                _ => {
                    println!("Fetching public Apple Music web developer token…");
                    fetch_web_developer_token().await?
                }
            };
            let user_token = music_user_token.or_else(|| existing.and_then(|t| t.music_user_token));
            let pair = TokenPair::new(dev_token, user_token);
            pair.validate()?;
            store.save(&pair)?;
            println!(
                "Saved credentials with 0600 permissions to {}",
                paths.tokens_file().display()
            );
        }
        AuthAction::FetchDevToken => {
            println!("Fetching public Apple Music web developer token…");
            let dev_token = fetch_web_developer_token().await?;
            let existing_user = store.load().ok().flatten().and_then(|t| t.music_user_token);
            let pair = TokenPair::new(dev_token, existing_user);
            pair.validate()?;
            store.save(&pair)?;
            println!(
                "Saved developer token ({} chars) to {}",
                pair.developer_token.len(),
                paths.tokens_file().display()
            );
        }
        AuthAction::Clear => {
            store.clear()?;
            println!("Cleared stored credentials.");
        }
    }
    Ok(())
}

/// Describe the Widevine CDM `am play` would use for this configuration.
fn describe_cdm(config: &AppConfig) -> String {
    if let Some(path) = config.cdm_path.as_ref() {
        return if path.is_file() {
            format!("{} (configured)", path.display())
        } else {
            format!("{} (configured but missing)", path.display())
        };
    }

    // `find` actually loads the library, so this reports a usable CDM rather
    // than a stale path left behind by an older Chrome install.
    match CdmEngine::find() {
        Ok(_) => match am_ui::runtime::discovered_cdm_path() {
            Some(path) => format!("{} (auto-detected)", path.display()),
            None => "auto-detected".to_string(),
        },
        Err(err) => format!("not detected ({err})"),
    }
}

fn build_client(store: &ChainedTokenStore<FileTokenStore>) -> Result<AppleMusicClient> {
    let tokens = store.load()?.context(
        "no Apple Music tokens configured; run `am auth set --developer-token <TOKEN> --music-user-token <USER_TOKEN>` or set AM_DEVELOPER_TOKEN",
    )?;
    Ok(AppleMusicClient::with_tokens(tokens)?)
}

async fn resolve_storefront(
    client: &AppleMusicClient,
    cli_override: Option<&str>,
    config: &AppConfig,
) -> Result<String> {
    if let Some(sf) = cli_override {
        return Ok(sf.to_string());
    }
    if let Some(ref sf) = config.storefront {
        return Ok(sf.clone());
    }
    match client.get_user_storefront().await {
        Ok(sf) => Ok(sf.id),
        Err(err) => {
            bail!(
                "could not resolve user storefront ({err}); pass `--storefront us` or set `storefront` in config.toml"
            )
        }
    }
}
