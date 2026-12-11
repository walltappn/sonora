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
            Some("player") => println!(
                "player: {} {}, {} to follow",
                event["phase"],
                event["track"]["name"],
                event["upcoming"].as_array().map_or(0, Vec::len),
            ),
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
    println!("order: {}", found["order"]);
    for query in ["drake", "taylor swift", "bohemian rhapsody"] {
        let found = core.block("search", &json!({ "query": query }))?;
        println!(
            "{query}: {} artist {} song {}",
            found["order"], found["artists"][0]["name"], found["tracks"][0]["name"],
        );
    }
    let song = &found["tracks"][0];
    println!("first: {song}");
    core.block(
        "play_related",
        &json!({ "id": song["id"], "searched": true }),
    )?;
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
    println!(
        "searched: {}",
        core.block("searched", &Value::Null)?[0]["name"]
    );
    let id = json!({ "id": song["id"], "kind": "track" });
    for detail in ["share", "song", "comments", "scrobblers", "top"] {
        let shown = core.block(detail, &id).map(|it| it.to_string());
        println!(
            "{detail}: {:?}",
            shown.map(|it| it.chars().take(300).collect::<String>())
        );
    }
    let radio = json!({ "id": song["artistId"], "kind": "artist" });
    println!("artist radio: {:?}", core.block("collection_radio", &radio));
    std::thread::sleep(Duration::from_secs(6));
    core.block("pause", &Value::Null)?;
    let album = core.block("album", &json!({ "id": song["albumId"] }));
    println!(
        "album: {:?}",
        album.map(|it| it["tracks"].as_array().map_or(0, Vec::len))
    );
    let artist = core.block("artist", &json!({ "id": song["artistId"] }));
    println!("artist: {:?}", artist.map(|it| it["name"].clone()));
    let artist_radio = json!({ "kind": "artist", "id": song["artistId"], "name": "artist" });
    println!("artist radio: {:?}", core.block("start_radio", &artist_radio));
    // three songs heard for half a minute each turn the home page into one made from them
    for _ in 0..3 {
        std::thread::sleep(Duration::from_secs(33));
        core.block("next", &Value::Null)?;
    }
    core.block("pause", &Value::Null)?;
    let liked = json!({ "kind": "track", "id": song["id"], "saved": true });
    println!("guest like: {:?}", core.block("save", &liked));
    println!("liked ids: {}", core.block("liked_ids", &Value::Null)?);
    for kind in ["tracks", "recent", "albums"] {
        let shown = core.block("library", &json!({ "kind": kind, "local": false }));
        let shown = shown.map(|it| it.as_array().map_or(0, Vec::len));
        println!("library {kind}: {shown:?}");
    }
    for shelf in core.block("home_page", &Value::Null)?.as_array().into_iter().flatten() {
        let items = shelf["items"].as_array().map_or(&[][..], Vec::as_slice);
        let names: Vec<_> = items.iter().take(3).map(|it| it["name"].to_string()).collect();
        println!("shelf {} ({}): {}", shelf["title"], items.len(), names.join(", "));
    }
    anyhow::ensure!(positions.load(Ordering::Relaxed) > 3, "no audio came out");
    Ok(())
}
