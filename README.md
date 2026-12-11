# apple-music-rs

Native Rust Apple Music client for Linux with a pluggable `PlaybackBackend` trait, an official web-DRM MusicKit JS audio backend, MPRIS2 desktop integration, and a clean workspace architecture.

Playback without a browser is available through the CDM bridge
([am-backend-cdm](./crates/am-backend-cdm)): it loads the Widevine CDM library
from an installed Chrome/Chromium in-process and decrypts streams through the
CDM's own API — no Chromium instance is spawned, and no key material ever
leaves the CDM. Private use.

See [PLAN.md](./PLAN.md) for the full architecture and phased build plan.
