//! Drives the core the way the iPhone app does: a guest YouTube Music session, a search, a few
//! quiet seconds of the first song, and its lyrics.
//!
//! `cargo run -p mobile --example smoke -- "some song"`. It signs YouTube Music in as a guest,
//! so do not run it on a machine whose Sonora is signed in to an account.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use sonora_mobile::Core;

fn main() -> anyhow::Result<()> {
    let query = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "Daft Punk Around the World".to_owned());
    let positions = Arc::new(AtomicU32::new(0));
    let heard = positions.clone();
    let core = Core::start(
        Arc::new(move |event: Value| match event["event"].as_str() {
            Some("position") if event["position"].as_f64() > Some(0.) => {
                heard.fetch_add(1, Ordering::Relaxed);
            }
            Some("player") => println!("player: {} {}", event["phase"], event["track"]["name"]),
            _ => println!("{event}"),
        }),
        std::env::temp_dir().join("sonora-smoke"),
        None,
    )?;
    core.block(
        "equalizer",
        &json!({ "enabled": true, "gains": [-24, -24, -24, -24, -24, -24, -24, -24, -24, -24] }),
    )?;
    core.block(
        "sign_in",
        &json!({ "slug": "youtube", "method": "anonymous" }),
    )?;
    std::thread::sleep(Duration::from_secs(3));
    let home = core.block("home", &Value::Null)?;
    println!("home: {} sections", home.as_array().map_or(0, Vec::len));
    let found = core.block("search", &json!({ "query": query }))?;
    for kind in ["tracks", "albums", "artists", "playlists"] {
        println!("{kind}: {}", found[kind].as_array().map_or(0, Vec::len));
    }
    let song = &found["tracks"][0];
    println!("first: {song}");
    core.block("play", &json!({ "ids": [song["id"]], "index": 0 }))?;
    std::thread::sleep(Duration::from_secs(12));
    println!("position reports: {}", positions.load(Ordering::Relaxed));
    core.block("pause", &Value::Null)?;
    let lyrics = core.block("lyrics", &json!({ "id": song["id"] }))?;
    println!(
        "lyrics: {} lines from {}, synced {}",
        lyrics["lines"].as_array().map_or(0, Vec::len),
        lyrics["source"],
        lyrics["synced"],
    );
    let album = core.block("album", &json!({ "id": song["albumId"] }));
    println!(
        "album: {:?}",
        album.map(|it| it["tracks"].as_array().map_or(0, Vec::len))
    );
    let artist = core.block("artist", &json!({ "id": song["artistId"] }));
    println!("artist: {:?}", artist.map(|it| it["name"].clone()));
    anyhow::ensure!(positions.load(Ordering::Relaxed) > 3, "no audio came out");
    Ok(())
}
