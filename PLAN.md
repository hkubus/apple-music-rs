# Native Rust Apple Music Client for Linux - Plan

## 1. Goal
Build a fast, lightweight Apple Music client for Linux written in Rust, with playback cleanly isolated behind a pluggable `PlaybackBackend` trait. Out of the box it ships an official web-DRM MusicKit JS audio backend (hidden Chromium/CEF helper, no Electron UI), while allowing any third-party or custom backend crate to plug into the same UI, API, queue, and MPRIS stack.

## 2. Key Constraints & Trade-offs
- **DRM & Audio Quality:** Apple Music streams are DRM-protected. On Linux, the official web playback path (MusicKit JS + Widevine CDM inside Chromium/CEF) caps at **256 kbps AAC** (no lossless ALAC or Spatial Audio). WebKitGTK/Tauri cannot play it because WebKitGTK does not ship Widevine.
- **Authentication:**
  - **Official / distributable:** Apple Developer account ($99/yr) to sign MusicKit developer JWTs, paired with user sign-in to obtain a `Music-User-Token`.
  - **Personal use:** User-supplied developer token and `media-user-token` from an authenticated `music.apple.com` session, stored securely via Linux Secret Service (`libsecret` / `oo7`) or a local restricted-permission file.
- **Pluggable Playback Boundary:** All DRM/audio specifics stay strictly inside a `PlaybackBackend` implementation. The rest of the application never touches browser IPC or audio decoding directly.

## 3. Cargo Workspace Architecture

```text
apple-music-rs/
├── crates/
│   ├── am-api/               # Apple Music REST API client (api.music.apple.com)
│   ├── am-core/              # Queue, playback state machine, SQLite cache, config
│   ├── am-playback/          # PlaybackBackend trait, TrackRef, PlaybackEvent types
│   ├── am-backend-musickit/  # Default backend: hidden Chromium/CEF + MusicKit JS IPC
│   ├── am-backend-mock/      # Reference/test backend stub showing how to write a custom backend
│   ├── am-mpris/             # Linux D-Bus MPRIS2 (media keys, lock screen, artwork)
│   └── am-ui/                # Front-end (ratatui TUI and/or gtk4-rs / iced GUI)
└── Cargo.toml
```

### Crate Responsibilities
1. **`am-api`**
   - Async `reqwest` client for `api.music.apple.com/v1`.
   - Endpoints: catalog search, library songs/albums/artists/playlists, storefront resolution, recently played, heavy rotation, playlist editing, and synced lyrics (TTML parser into timed lines).
   - Automatic token refresh hooks and rate-limit backoff.
2. **`am-core`**
   - Deterministic queue manager (up next, shuffle, repeat one/all, history).
   - Local SQLite cache for library metadata and disk cache for album artwork thumbnails so browsing feels instant.
   - Event bus (`tokio::sync::broadcast`) connecting backend events, UI, and MPRIS.
3. **`am-playback` (The Pluggable Trait)**
   ```rust
   #[async_trait]
   pub trait PlaybackBackend: Send + Sync {
       async fn play(&self, track: TrackRef) -> Result<()>;
       async fn pause(&self) -> Result<()>;
       async fn resume(&self) -> Result<()>;
       async fn seek(&self, position_ms: u64) -> Result<()>;
       async fn set_volume(&self, volume: f32) -> Result<()>; // 0.0..=1.0
       fn events(&self) -> broadcast::Receiver<PlaybackEvent>;
       async fn shutdown(&self) -> Result<()>;
   }
   ```
   - `PlaybackEvent`: `Playing`, `Paused`, `Buffering`, `Position(u64)`, `TrackEnded`, `Error(String)`.
   - Anyone wanting a custom backend (local files, PipeWire/MPD bridge, or their own playback engine) implements `PlaybackBackend` in a separate crate and selects it via Cargo feature or config.
4. **`am-backend-musickit` (Default Backend)**
   - Spawns a single lightweight headless/hidden Chromium (or CEF) child process serving a minimal local HTML+JS page that loads official `musickit.js` v3.
   - Communicates over a local loopback WebSocket (ephemeral port + random per-launch auth token).
   - Handles play/pause/seek/volume commands and streams playback state + timestamps back to `am-core`.
   - Cleanly terminates the helper process on exit (and restarts it on crash).
5. **Custom Native Rust `PlaybackBackend` (Architecture for Third-Party / Self-Hosted Backends)**
   Any external crate implementing `PlaybackBackend` without a browser follows this pipeline:
   - **Stream resolution & license:** Given `TrackRef { track_id, storefront }`, resolves the HLS manifest (`.m3u8` + fragmented MP4 segments in AAC or ALAC) and obtains the decryption key for the stream (the DRM/CDM step is supplied by the external backend itself).
   - **Async prefetch & ring buffer:** A `tokio` task downloads upcoming segments ahead of the playhead for gapless transitions and handles `seek(position_ms)` by jumping to the matching segment timestamp.
   - **Pure-Rust demux & decode (`symphonia`):** A dedicated decode thread unpacks the fMP4 segments and decodes AAC or ALAC into interleaved `f32` PCM frames.
   - **Native audio output (`pipewire-rs` or `cpal`):** Streams PCM directly to PipeWire/ALSA with software volume scaling and pushes `Playing`, `Position(ms)`, `TrackEnded`, and `Error` events back to `am-core`.
   - **Zero UI/Core coupling:** Because `am-core`, `am-mpris`, and `am-ui` only depend on `am-playback`, switching between `am-backend-musickit` and a custom native Rust backend is a single Cargo feature or config switch.
6. **`am-mpris`**
   - Exposes `org.mpris.MediaPlayer2` and `org.mpris.MediaPlayer2.Player` over session D-Bus (`zbus`).
   - Supports hardware media keys, Wayland/GNOME/KDE/Hyprland widgets, seek bar, and local cached album art URIs.
7. **`am-ui`**
   - Thin reactive layer over `am-core` so multiple front-ends can coexist:
     - **Option A (`ratatui` TUI):** Fastest to build, tiny RAM footprint, vim-style navigation, great for daily terminal use.
     - **Option B (`gtk4-rs` or `iced` GUI):** Native Linux desktop app with album art grids, synced lyrics panel, and system tray.

## 4. Phased Build Plan

### Phase 1 - Core & API
- Scaffold Cargo workspace and config/token storage.
- Implement `am-api` (auth, storefront, search, library albums/playlists/tracks, artwork URLs).
- Add SQLite library cache and queue state machine in `am-core`.
- Verify with a minimal CLI smoke test (`am search "..."`, `am library`).

### Phase 2 - Pluggable Playback & MusicKit Backend
- Define `PlaybackBackend` trait and event types in `am-playback`.
- Implement `am-backend-mock` (reference implementation + unit tests for queue transitions).
- Implement `am-backend-musickit` (loopback WebSocket bridge + minimal MusicKit JS page + managed Chromium process).
- Verify end-to-end audio playback, seek, volume, and auto-advance to next track.

### Phase 3 - Linux Desktop Integration
- Implement `am-mpris` via `zbus` (play/pause/next/prev/seek, metadata, artwork).
- Wire clean signal handling (`SIGINT`/`SIGTERM`) so the browser helper never orphans.

### Phase 4 - UI
- Build the chosen front-end (`ratatui` TUI first for quick end-to-end usability, or jump straight to `gtk4-rs`/`iced` GUI).
- Screens: Home / Recently Played, Library (Albums, Playlists, Songs), Search, Now Playing + Queue, Synced Lyrics.

### Phase 5 - Polish & Packaging
- Optional extras: Discord RPC, Last.fm / ListenBrainz scrobbling, keyboard shortcuts, system tray.
- Package for Arch (`PKGBUILD`) / Debian (`.deb`) and add `.desktop` entry.

## 5. Architecture Decisions
1. **Front-end:** Native Linux GUI in **`gpui`** (official standalone crate, GPU-accelerated) styled with **Material 3 Expressive** (dynamic tonal palettes from album artwork, spring-animated expressive shapes/controls, wavy seekbar, album art grids, synced lyrics). `am-core` and `am-playback` remain completely decoupled from the UI layer. Phase 1 ships a minimal `am` CLI smoke test first.
2. **MusicKit helper:** Use the system's installed Chromium/Chrome binary (zero extra bundle size).
3. **Auth flow:** Personal-use token config first (restricted-permission config file with extensible `TokenStore` / `AuthProvider` traits for Linux Secret Service and full Apple Developer JWT + OAuth sign-in later).
