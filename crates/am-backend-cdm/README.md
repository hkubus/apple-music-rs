# am-backend-cdm — Widevine CDM bridge

Plays Widevine-protected Apple Music streams natively, **without a browser
process**. It loads the official Widevine CDM library (`libwidevinecdm.so`)
that ships with the user's installed Google Chrome or Chromium directly into
the player process and drives it through the same CDM interface
(`content_decryption_module.h`, version 11) that Chromium itself uses.

## How it works

```text
EXT-X-KEY (Widevine, data: URI with PSSH)
    -> WidevineCdmFactory (DrmCipherProvider)   am-backend-native hook
    -> CdmEngine::create_session                CDM generates license request
    -> HttpLicenseClient                        request -> license server
    -> CdmEngine::update_session                response -> CDM (key stays inside)
    -> WidevineCdmCipher: SegmentCipher
         init:  enca -> mp4a, drop sinf         plain demuxer accepts it
         segs:  moof/trun/senc parse, per-sample CDM Decrypt, senc zeroed
    -> existing am-backend-native pipeline unchanged
```

No key material ever leaves the CDM: the bridge only shuttles opaque license
messages and ciphertext, exactly like a browser does. Sessions are temporary
and nothing is persisted (the host answers `CreateFileIO` with null).

## Finding the CDM

`CdmEngine::find` probes, in order:

1. `AM_CDM_PATH` (environment variable),
2. standard Google Chrome / Chromium install paths (deb/rpm, Arch, snap,
   flatpak),
3. Chrome's component-updater profile directory (`~/.config/google-chrome/
   WidevineCdm/<version>/libwidevinecdm.so`).

A path can also be pinned via `WidevineCdmFactory::new(Some(path), …)`.

## License transport

`HttpLicenseClient::apple_music()` posts raw CDM license messages to the web
player's license endpoint. Authentication headers (`Music-User-Token`,
`Authorization`, …) are added with `.header(..)`; servers that wrap the
license in JSON can be decoded with `.json_field("license")`. If Apple
changes the endpoint, build the client from a captured session with
`HttpLicenseClient::new(url)` instead.

## Wiring

```rust
use am_backend_cdm::{HttpLicenseClient, WidevineCdmFactory};
use am_backend_native::{Fetcher, NativeBackend, StaticResolver};
use std::sync::Arc;

let transport = Arc::new(HttpLicenseClient::apple_music()
    .header("Music-User-Token", "<token>"));
let fetcher = Fetcher::new()
    .with_drm_provider(Arc::new(WidevineCdmFactory::new(None, transport)));

// … then NativeBackend::builder().resolver(resolver).fetcher(fetcher).build()
```

FairPlay-only streams still fail with `NativeError::ProtectedStream`: Linux
has no FairPlay CDM to bridge.

## Testing without a CDM

The integration tests compile a mock CDM (`tests/support/mock_cdm.c`) into a
shared library at test time and load it through the production loader, so the
entire FFI path — instance creation, host callbacks, promises, license
exchange, decrypt buffers — is exercised without a real CDM. A real
`libwidevinecdm.so` can only be verified on a machine that has one; if it
misbehaves, diff `src/cdm.rs` against the upstream
`content_decryption_module.h` for the browser's CDM version.

## Scope and terms

This is a private-use interoperability layer for a subscriber's own playback;
streaming Apple Music through a non-Apple client is against Apple's terms of
service. The CDM enforces Apple's license terms (audio is capped at the web
tier's 256 kbps AAC).
