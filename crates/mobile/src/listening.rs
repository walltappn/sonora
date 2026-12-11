//! What was listened to: the history kept on this device, and the listens that wait for a
//! scrobbling service to take them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use music::Track;
use scrobble::Play;
use serde::{Deserialize, Serialize};

/// How many listens the history keeps.
const KEPT_PLAYS: usize = 1000;
/// How many listens may wait for a service that cannot be reached.
const KEPT_PENDING: usize = 500;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Heard {
    pub track: Track,
    /// When it started, in seconds since the epoch.
    pub at: u64,
    /// The service it played from, `None` for a file.
    #[serde(default)]
    pub provider: Option<String>,
}

/// A listen still to be sent, with the id of the service it goes to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Waiting {
    pub service: String,
    pub play: Play,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// Newest first.
    pub plays: Vec<Heard>,
    /// Oldest first.
    pub pending: Vec<Waiting>,
}

impl History {
    fn path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("sonora")
            .join("mobile-history.json")
    }

    pub fn load() -> Self {
        let Ok(body) = std::fs::read(Self::path()) else {
            return Self::default();
        };
        serde_json::from_slice(&body).unwrap_or_else(|error| {
            log::warn!("history: cannot read it, starting over: {error}");
            Self::default()
        })
    }

    /// Writes beside the file and swaps it in, so a kill mid-write loses nothing.
    pub fn save(&self) {
        let path = Self::path();
        let write = || -> anyhow::Result<()> {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let fresh = path.with_extension("json.new");
            std::fs::write(&fresh, serde_json::to_vec(self)?)?;
            Ok(std::fs::rename(&fresh, &path)?)
        };
        if let Err(error) = write() {
            log::warn!("history: cannot save it: {error:#}");
        }
    }

    pub fn add(&mut self, track: Track, at: SystemTime, provider: Option<String>) {
        let at = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        self.plays.insert(
            0,
            Heard {
                track,
                at,
                provider,
            },
        );
        self.plays.truncate(KEPT_PLAYS);
    }

    pub fn wait(&mut self, service: &str, play: Play) {
        let service = service.to_owned();
        self.pending.push(Waiting { service, play });
        let over = self.pending.len().saturating_sub(KEPT_PENDING);
        self.pending.drain(..over);
    }

    /// Every song heard, once each, the last heard first.
    pub fn recent(&self) -> Vec<Track> {
        let mut seen = std::collections::HashSet::new();
        self.plays
            .iter()
            .filter(|heard| seen.insert(heard.track.id.as_ref()))
            .map(|heard| heard.track.clone())
            .collect()
    }

    /// The songs heard the most, the most heard first and the last heard first among equals.
    pub fn top(&self, limit: usize) -> Vec<Track> {
        let mut counts = HashMap::<_, usize>::new();
        for heard in &self.plays {
            *counts.entry(heard.track.id.as_ref()).or_default() += 1;
        }
        let mut tracks = self.recent();
        tracks.sort_by_key(|track| std::cmp::Reverse(counts[&track.id.as_ref()]));
        tracks.truncate(limit);
        tracks
    }
}

/// The listen under way, and how much of it was really heard.
pub struct Listen {
    /// The place in the queue it plays from, which tells two plays of one song apart.
    pub uid: String,
    pub track: Track,
    pub started: SystemTime,
    /// Whether it has already counted as a play for the services.
    pub counted: bool,
    /// Whether it is already in the history.
    pub noted: bool,
    listened: Duration,
    since: Option<Instant>,
}

impl Listen {
    pub fn new(uid: &str, track: Track) -> Self {
        Self {
            uid: uid.to_owned(),
            track,
            started: SystemTime::now(),
            counted: false,
            noted: false,
            listened: Duration::ZERO,
            since: None,
        }
    }

    /// Runs the clock while `playing`, and answers how long was listened so far.
    pub fn tick(&mut self, playing: bool) -> Duration {
        let now = Instant::now();
        if let Some(since) = self.since.take() {
            self.listened += now - since;
        }
        self.since = playing.then_some(now);
        self.listened
    }

    pub fn play(&self) -> Play {
        let artists: Vec<_> = self
            .track
            .artist_refs
            .iter()
            .map(|artist| artist.name.clone())
            .collect();
        Play {
            artist: artists
                .first()
                .cloned()
                .unwrap_or_else(|| self.track.artists.to_string()),
            title: self.track.name.clone(),
            album: Some(self.track.album.to_string()).filter(|album| !album.is_empty()),
            duration: self.track.duration,
            at: self.started,
            isrc: self.track.meta.isrc.clone(),
            artists,
            track_number: Some(self.track.track_number).filter(|number| *number > 0),
            disc_number: Some(self.track.disc_number).filter(|number| *number > 0),
            source: None,
        }
    }
}
