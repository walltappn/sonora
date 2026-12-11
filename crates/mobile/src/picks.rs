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
            "for_you" => self.for_you().await,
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

    /// Shelves of what was heard here on the signed-in service: songs like it, what was heard
    /// last, the radios started lately and radios of the songs and artists heard the most.
    async fn for_you(self: &Arc<Self>) -> Result<Value> {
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
        let mut shelves = Vec::new();

        let recent = once_each(heard.iter());
        let liked = most_heard(&heard);
        let seeds: Vec<_> = once_each(recent.iter().take(1).chain(liked.iter()))
            .into_iter()
            .take(SEEDS)
            .collect();
        let found = futures::future::join_all(seeds.iter().map(|seed| async move {
            let id = seed.id.as_ref().and_then(TrackId::provider)?;
            self.similar(id).await.ok()
        }))
        .await;
        let known: HashSet<_> = heard.iter().filter_map(|track| track.id.clone()).collect();
        let mut lanes: Vec<_> = found.into_iter().flatten().map(Vec::into_iter).collect();
        let mut fresh = Vec::new();
        let mut taken = HashSet::new();
        // deals the radios out in turn, so each seed has its say near the top
        while fresh.len() < SHELF && !lanes.is_empty() {
            lanes.retain_mut(|lane| match lane.next() {
                Some(track) => {
                    let id = track.id.clone();
                    if track.playable
                        && id.as_ref().is_some_and(|id| !known.contains(id))
                        && taken.insert(id)
                    {
                        fresh.push(track);
                    }
                    true
                }
                None => false,
            });
        }
        fresh.truncate(SHELF);
        shelves.push(self.songs("Recommended for You", &fresh));
        shelves.push(self.songs("Recently Played", &recent[..recent.len().min(SHELF)]));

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
        shelves.push(json!({ "title": "Your Radios", "items": items }));

        let started: HashSet<_> = started
            .iter()
            .map(|it| (it.kind.clone(), it.id.clone()))
            .collect();
        let mut suggested: Vec<Radio> = liked
            .iter()
            .take(SUGGESTED_SONGS)
            .filter_map(|track| {
                Some(Radio {
                    kind: "track".to_owned(),
                    id: track.id.as_ref()?.to_string(),
                    name: track.name.clone(),
                    cover: track.cover.as_deref().map(str::to_owned),
                    provider: slug.clone(),
                    track: Some(track.clone()),
                })
            })
            .collect();
        suggested.extend(
            artists_heard(&heard, &slug)
                .into_iter()
                .take(SUGGESTED_ARTISTS),
        );
        suggested.retain(|radio| !started.contains(&(radio.kind.clone(), radio.id.clone())));
        let items: Vec<_> = suggested
            .iter()
            .map(|radio| match radio.kind.as_str() {
                "artist" => radio.item("Like this artist"),
                _ => radio.item("Like this song"),
            })
            .collect();
        shelves.push(json!({ "title": "Radios for You", "items": items }));

        shelves.retain(|shelf| shelf["items"].as_array().is_some_and(|it| !it.is_empty()));
        Ok(Value::Array(shelves))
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
