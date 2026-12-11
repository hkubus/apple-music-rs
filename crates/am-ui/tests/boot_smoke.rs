//! Manual smoke test: boot the live runtime and exercise the async API, artwork,
//! lyrics, and reload paths without opening a window.
//!
//! Ignored by default because it touches the network, the local CDM install, and
//! the session D-Bus. Run it with:
//!
//! ```text
//! cargo test -p am-ui --test boot_smoke -- --ignored --nocapture
//! ```

use am_playback::TrackRef;
use am_ui::runtime::AppRuntime;

#[test]
#[ignore = "touches the network, D-Bus, and the local CDM install"]
fn boot_smoke() {
    let runtime = AppRuntime::boot();
    let status = runtime.status();
    println!("status: {status:?}");
    println!("headline: {}", status.headline());
    println!("live: {}", runtime.is_live());
    println!("authenticated: {}", runtime.is_authenticated());
    println!("storefront: {}", runtime.storefront());
    println!("mpris connected: {}", runtime.mpris_connected());
    println!("cdm: {:?}", runtime.cdm_path());
    println!("artwork dir: {:?}", runtime.artwork_dir());
    println!("cache stats: {:?}", runtime.cache_stats());
    println!("library: {:?}", runtime.read_library().map(|l| l.total()));

    let snapshot = runtime
        .snapshot()
        .blocking_recv()
        .expect("controller snapshot task");
    println!("snapshot: {snapshot:?}");

    // Live catalog search.
    let search = runtime
        .search_catalog("daft punk", 5)
        .blocking_recv()
        .expect("search task");
    println!(
        "search: {:?}",
        search
            .as_ref()
            .map(|results| (results.total(), results.query.clone()))
    );

    // Live synced lyrics for a stable catalog track.
    let lyrics = runtime
        .lyrics(TrackRef::catalog("1440833098", runtime.storefront()))
        .blocking_recv()
        .expect("lyrics task");
    println!(
        "lyrics: {:?}",
        lyrics
            .as_ref()
            .map(|lyrics| lyrics.as_ref().map(|l| l.lines.len()))
    );

    // Live artwork download through the disk cache.
    if let Ok(results) = &search
        && let Some(song) = results.songs.first()
        && let Some(artwork) = song.attributes.artwork.clone()
    {
        let path = runtime
            .fetch_artwork(artwork, 300)
            .blocking_recv()
            .expect("artwork task");
        println!(
            "artwork: {:?} exists={:?}",
            path,
            path.as_ref().map(|path| path.exists())
        );
    }

    runtime.shutdown();
    println!("shutdown complete");
}
