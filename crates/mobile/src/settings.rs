//! What the app remembers between launches, as one JSON file in its data folder.

use std::path::PathBuf;

use logic::queue::Resume;
use music::Track;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The slug of the provider signed in to last.
    pub provider: Option<String>,
    pub quality: String,
    pub normalisation: bool,
    pub gapless: bool,
    /// Whether similar songs follow once the queue runs out.
    pub autoplay: bool,
    /// Whether sections that are not music are skipped, where the service knows them.
    pub skip_segments: bool,
    /// The songs picked in search, the last picked first.
    pub searched: Vec<Track>,
    /// The songs liked without an account, which the service has nowhere to keep, the last first.
    pub guest_liked: Vec<Track>,
    /// The radios started lately, the last first.
    pub radios: Vec<crate::picks::Radio>,
    pub shuffle: bool,
    pub repeat: String,
    pub equalizer: bool,
    /// The gain of each of the ten bands, in decibels.
    pub gains: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume<String>>,
    /// The songs kept for offline playback, with the provider that keeps each.
    pub downloads: Vec<Download>,
    pub stations: Vec<Station>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Download {
    pub provider: String,
    pub track: Track,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Station {
    pub name: String,
    pub address: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: None,
            quality: "high".to_owned(),
            normalisation: true,
            gapless: true,
            autoplay: true,
            skip_segments: false,
            searched: Vec::new(),
            guest_liked: Vec::new(),
            radios: Vec::new(),
            shuffle: false,
            repeat: "off".to_owned(),
            equalizer: false,
            gains: vec![0.; 10],
            resume: None,
            downloads: Vec::new(),
            stations: Vec::new(),
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("sonora")
            .join("mobile.json")
    }

    pub fn load() -> Self {
        let Ok(body) = std::fs::read(Self::path()) else {
            return Self::default();
        };
        serde_json::from_slice(&body).unwrap_or_else(|error| {
            log::warn!("settings: cannot read them, starting over: {error}");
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
            log::warn!("settings: cannot save them: {error:#}");
        }
    }
}
