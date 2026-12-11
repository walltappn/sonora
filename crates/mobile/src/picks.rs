//! Radios, and the shelves at the top of the home page made from what was listened to here.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use music::{GenreItem, Track, TrackId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::core::{Core, lock, text};
use crate::wire;

/// How many radios started by hand are remembered.
const KEPT_RADIOS: usize = 12;
/// How many songs each shelf holds.
const SHELF: usize = 20;
/// How many radios are suggested from the songs and the artists heard the most.
const SUGGESTED_SONGS: usize = 4;
const SUGGESTED_ARTISTS: usize = 4;
/// How many songs heard here seed the recommendations.
const SEEDS: usize = 3;
/// How many different songs have to be heard before the home page is made from them.
const NEW_LISTENER: usize = 3;
/// How many of the artists heard the most are shown, and how many of them get shelves of their own.
const TOP_ARTISTS: usize = 8;
const ARTIST_PAGES: usize = 2;
/// How many of the service's own shelves follow the ones made from what was heard.
const SERVICE_SHELVES: usize = 4;

/// A radio as the home page lists it: what it grows from, and how to show it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Radio {
    /// `track`, `artist`, `album` or `playlist`.
    pub kind: String,
    pub id: String,
    pub name: String,
    pub cover: Option<String>,
    /// The provider it plays from.
    pub provider: String,
    /// The song a song's radio grows from, so it can be played again by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
}

impl Radio {
    fn item(&self, subtitle: &str) -> Value {
        json!({
            "kind": "radio",
            "id": format!("{}:{}", self.kind, self.id),
            "name": format!("{} Radio", self.name),
            "subtitle": subtitle,
            "cover": self.cover,
            "art": self.cover,
            "seed": { "kind": self.kind, "id": self.id, "name": self.name, "cover": self.cover },
        })
    }
}

impl Core {
    /// The requests this part of the core answers, or `None` for one it does not know.
    pub async fn picks(self: &Arc<Self>, method: &str, args: &Value) -> Option<Result<Value>> {
        Some(match method {
            "start_radio" => self.start_radio(args).await,
            "home_page" => self.home_page().await,
            _ => return None,
        })
    }

    /// Starts the radio of a song, an artist, an album or a playlist, and remembers it.
    async fn start_radio(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let (kind, id) = (text(args, "kind")?, text(args, "id")?);
        let provider = self.streaming()?.provider.slug().to_owned();
        let track = match kind {
            "track" => Some(self.track(id)?),
            "artist" | "album" | "playlist" => None,
            _ => bail!("there is no radio of a {kind}"),
        };
        let radio = Radio {
            kind: kind.to_owned(),
            id: id.to_owned(),
            name: text(args, "name")?.to_owned(),
            cover: args["cover"].as_str().map(str::to_owned),
            provider,
            track,
        };
        match kind {
            "track" => self.call_on("play_related", &json!({ "id": id })).await?,
            _ => self.call_on("collection_radio", args).await?,
        };
        self.change(|settings| {
            settings
                .radios
                .retain(|kept| (&kept.kind, &kept.id) != (&radio.kind, &radio.id));
            settings.radios.insert(0, radio);
            settings.radios.truncate(KEPT_RADIOS);
        });
        Ok(Value::Null)
    }

    /// The home page. A listener new to the service sees the service's own picks; once a few
    /// songs were heard here, the page is made from them, and the service's picks follow.
    async fn home_page(self: &Arc<Self>) -> Result<Value> {
        let slug = self.streaming()?.provider.slug().to_owned();
        let heard: Vec<Track> = {
            let history = lock(&self.history);
            history
                .plays
                .iter()
                .filter(|heard| heard.provider.as_deref() == Some(slug.as_str()))
                .map(|heard| heard.track.clone())
                .collect()
        };
        let recent = once_each(heard.iter());
        let mut shelves = match recent.len() < NEW_LISTENER {
            true => self.starting_out(&recent, &slug),
            false => self.made_for(&heard, &recent, &slug).await,
        };
        let theirs = match self.home().await {
            Ok(Value::Array(theirs)) => theirs,
            Ok(_) => Vec::new(),
            // what was heard here is still worth showing
            Err(error) if !shelves.is_empty() => {
                log::warn!("home: the service's picks did not come: {error:#}");
                Vec::new()
            }
            Err(error) => return Err(error),
        };
        let kept = match recent.len() < NEW_LISTENER {
            true => theirs.len(),
            false => SERVICE_SHELVES,
        };
        shelves.extend(theirs.into_iter().take(kept));
        shelves.retain(|shelf| shelf["items"].as_array().is_some_and(|it| !it.is_empty()));
        Ok(Value::Array(shelves))
    }

    /// What the page opens with for a listener who has barely started: what little they heard.
    fn starting_out(&self, recent: &[Track], slug: &str) -> Vec<Value> {
        vec![
            self.songs("Recently Played", recent),
            self.started_radios(slug).0,
        ]
    }

    /// Shelves made from what was heard: songs like the last one and the favourite ones, the
    /// artists heard the most and more of theirs, and radios.
    async fn made_for(
        self: &Arc<Self>,
        heard: &[Track],
        recent: &[Track],
        slug: &str,
    ) -> Vec<Value> {
        let liked = most_heard(heard);
        let last = recent.first().cloned();
        let seeds: Vec<_> = once_each(last.iter().chain(liked.iter()))
            .into_iter()
            .take(SEEDS)
            .collect();
        let artists: Vec<_> = artists_heard(heard, slug)
            .into_iter()
            .take(TOP_ARTISTS)
            .collect();
        let api = match self.streaming() {
            Ok(active) => active.session.api.clone(),
            Err(_) => return Vec::new(),
        };
        let (found, pages) = futures::future::join(
            futures::future::join_all(seeds.iter().map(|seed| async move {
                let id = seed.id.as_ref().and_then(TrackId::provider)?;
                self.similar(id).await.ok()
            })),
            futures::future::join_all(artists.iter().take(ARTIST_PAGES).map(|artist| {
                let api = api.clone();
                async move { api.artist(&artist.id).await.ok() }
            })),
        )
        .await;
        let known: HashSet<_> = heard.iter().filter_map(|track| track.id.clone()).collect();
        let fresh = |tracks: &[Track]| -> Vec<Track> {
            tracks
                .iter()
                .filter(|track| track.playable)
                .filter(|track| track.id.as_ref().is_some_and(|id| !known.contains(id)))
                .cloned()
                .collect()
        };
        let mut lanes: Vec<Vec<Track>> = found
            .into_iter()
            .map(|it| fresh(&it.unwrap_or_default()))
            .collect();
        let mut shelves = Vec::new();

        // the last song gets a shelf of its own, and gives the rest less of the same
        let mut taken = HashSet::new();
        if let (Some(last), Some(first)) = (&last, lanes.first_mut())
            && !first.is_empty()
        {
            let own: Vec<_> = first.drain(..first.len().min(SHELF)).collect();
            taken.extend(own.iter().filter_map(|track| track.id.clone()));
            shelves.push(self.songs(&format!("Because You Listened to {}", last.name), &own));
        }
        let mut mixed = Vec::new();
        let mut lanes: Vec<_> = lanes.into_iter().map(Vec::into_iter).collect();
        // deals the lanes out in turn, so each seed has its say near the top
        while mixed.len() < SHELF && !lanes.is_empty() {
            lanes.retain_mut(|lane| match lane.next() {
                Some(track) => {
                    if track.id.clone().is_some_and(|id| taken.insert(id)) {
                        mixed.push(track);
                    }
                    true
                }
                None => false,
            });
        }
        mixed.truncate(SHELF);
        shelves.insert(0, self.songs("Recommended for You", &mixed));
        shelves.push(self.songs("Recently Played", &recent[..recent.len().min(SHELF)]));

        let items: Vec<_> = artists
            .iter()
            .enumerate()
            .map(|(at, artist)| {
                let page = pages.get(at).and_then(Option::as_ref);
                GenreItem::Artist(music::SavedArtist {
                    id: music::ItemId::read(&artist.id),
                    name: artist.name.clone(),
                    cover: page
                        .and_then(|page| page.cover_large.clone())
                        .or_else(|| artist.cover.clone()),
                    ..music::SavedArtist::default()
                })
            })
            .collect();
        shelves.push(wire::section("Your Top Artists", &items));

        // the artists heard the most, each with more of theirs
        for (artist, page) in artists.iter().zip(&pages) {
            let Some(page) = page else {
                continue;
            };
            let songs = fresh(&page.top_tracks);
            if !songs.is_empty() {
                shelves.push(self.songs(&format!("More from {}", artist.name), &songs));
            }
            let albums: Vec<_> = page.albums.iter().cloned().map(GenreItem::Album).collect();
            if !albums.is_empty() {
                shelves.push(wire::section(&format!("{} Albums", artist.name), &albums));
            }
        }

        let (yours, started) = self.started_radios(slug);
        shelves.push(yours);
        let mut suggested: Vec<Radio> = liked
            .iter()
            .chain(recent.iter())
            .take(SUGGESTED_SONGS)
            .filter_map(|track| {
                Some(Radio {
                    kind: "track".to_owned(),
                    id: track.id.as_ref()?.to_string(),
                    name: track.name.clone(),
                    cover: track.cover.as_deref().map(str::to_owned),
                    provider: slug.to_owned(),
                    track: Some(track.clone()),
                })
            })
            .collect();
        suggested.extend(artists.iter().take(SUGGESTED_ARTISTS).cloned());
        suggested.retain(|radio| !started.contains(&(radio.kind.clone(), radio.id.clone())));
        let items: Vec<_> = suggested
            .iter()
            .map(|radio| match radio.kind.as_str() {
                "artist" => radio.item("Like this artist"),
                _ => radio.item("Like this song"),
            })
            .collect();
        shelves.push(json!({ "title": "Radios for You", "items": items }));
        shelves
    }

    /// The shelf of radios started lately on this service, and which they are.
    fn started_radios(&self, slug: &str) -> (Value, HashSet<(String, String)>) {
        let started: Vec<_> = lock(&self.settings)
            .radios
            .iter()
            .filter(|radio| radio.provider == slug)
            .cloned()
            .collect();
        for radio in &started {
            if let Some(track) = &radio.track {
                self.out(std::slice::from_ref(track));
            }
        }
        let items: Vec<_> = started
            .iter()
            .map(|radio| radio.item("Played lately"))
            .collect();
        let which = started
            .iter()
            .map(|it| (it.kind.clone(), it.id.clone()))
            .collect();
        (json!({ "title": "Your Radios", "items": items }), which)
    }

    /// A shelf of songs, which the app can then play by id.
    fn songs(&self, title: &str, tracks: &[Track]) -> Value {
        self.out(tracks);
        let items: Vec<_> = tracks.iter().cloned().map(GenreItem::Track).collect();
        wire::section(title, &items)
    }

    /// Answers a request as if the app had sent it.
    async fn call_on(self: &Arc<Self>, method: &str, args: &Value) -> Result<Value> {
        self.extra(method, args)
            .await
            .context("there is no such request")?
    }
}

/// Every song once, in the order given.
fn once_each<'a>(tracks: impl Iterator<Item = &'a Track>) -> Vec<Track> {
    let mut seen = HashSet::new();
    tracks
        .filter(|track| track.id.is_some() && seen.insert(track.id.clone()))
        .cloned()
        .collect()
}

/// The songs heard more than once, the most heard first.
fn most_heard(heard: &[Track]) -> Vec<Track> {
    let mut counts = HashMap::<_, usize>::new();
    for track in heard {
        *counts.entry(track.id.clone()).or_default() += 1;
    }
    let mut tracks = once_each(heard.iter());
    tracks.retain(|track| counts[&track.id] > 1);
    tracks.sort_by_key(|track| std::cmp::Reverse(counts[&track.id]));
    tracks
}

/// The artists heard the most, each with the cover of a song of theirs.
fn artists_heard(heard: &[Track], slug: &str) -> Vec<Radio> {
    let mut counts: HashMap<String, (usize, Radio)> = HashMap::new();
    for track in heard {
        let Some(artist) = track.artist_refs.iter().find(|artist| !artist.channel) else {
            continue;
        };
        let Some(id) = &artist.id else {
            continue;
        };
        let entry = counts.entry(id.to_string()).or_insert_with(|| {
            let radio = Radio {
                kind: "artist".to_owned(),
                id: id.to_string(),
                name: artist.name.clone(),
                cover: track.cover.as_deref().map(str::to_owned),
                provider: slug.to_owned(),
                track: None,
            };
            (0, radio)
        });
        entry.0 += 1;
    }
    let mut all: Vec<_> = counts.into_values().collect();
    all.sort_by(|one, other| other.0.cmp(&one.0).then(one.1.name.cmp(&other.1.name)));
    all.into_iter().map(|(_, radio)| radio).collect()
}
