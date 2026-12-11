//! The queue and the two engines that play it: the signed-in provider's, and the one for files
//! and radio stations. Everything here answers at once; the core feeds it the engines' events.

use std::time::Duration;

use logic::live::ListenMode;
use logic::queue::{Order, QueuePosition};
use music::connect::Repeat;
use music::{Player, Track, TrackId};
use serde_json::{Value, json};

use crate::wire;

/// How near a song's end the next one is fetched.
const PRELOAD_BEFORE_END: Duration = Duration::from_secs(10);
/// How many upcoming songs the queue screen is sent.
const SHOWN_UPCOMING: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Loading,
    Playing,
    Paused,
}

impl Phase {
    fn id(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Loading => "loading",
            Self::Playing => "playing",
            Self::Paused => "paused",
        }
    }
}

/// An engine, with the number that tells its events from those of one it replaced.
pub struct Engine {
    pub player: Box<dyn Player>,
    pub generation: u64,
}

pub struct Deck {
    pub order: Order<String>,
    pub streaming: Option<Engine>,
    pub files: Option<Engine>,
    pub phase: Phase,
    pub position: Duration,
    pub duration: Duration,
    pub repeat: Repeat,
    /// What the listener last asked for, which the engine may not have caught up with.
    pub wants_play: bool,
    /// Whether the engine holds nothing of the current song, so play has to load it first.
    pub unloaded: bool,
    pub failures: u8,
    /// What a live station says it plays.
    pub title: Option<String>,
    lined_up: Option<TrackId>,
}

impl Deck {
    pub fn new(shuffle: bool, repeat: Repeat) -> Self {
        Self {
            order: Order::new(shuffle),
            streaming: None,
            files: None,
            phase: Phase::Idle,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            repeat,
            wants_play: false,
            unloaded: false,
            failures: 0,
            title: None,
            lined_up: None,
        }
    }

    pub fn current_id(&self) -> Option<&TrackId> {
        self.order.current()?.id.as_ref()
    }

    pub fn engine(&self, id: &TrackId) -> Option<&dyn Player> {
        match id.plays_locally() {
            true => self.files.as_ref(),
            false => self.streaming.as_ref(),
        }
        .map(|engine| engine.player.as_ref())
    }

    pub fn active(&self) -> Option<&dyn Player> {
        self.engine(self.current_id()?)
    }

    /// Loads the current song from `at`. False when there is none, or nothing to play it with.
    pub fn load(&mut self, at: Duration, seamless: bool) -> bool {
        let Some(track) = self.order.current().cloned() else {
            self.phase = Phase::Idle;
            return false;
        };
        self.lined_up = None;
        self.title = None;
        self.position = at;
        self.duration = track.duration;
        let Some(id) = track.id else {
            return false;
        };
        // the engine the song does not play through may still be sounding
        let other = match id.plays_locally() {
            true => self.streaming.as_ref(),
            false => self.files.as_ref(),
        };
        if let Some(other) = other {
            other.player.stop();
        }
        let loaded = self
            .engine(&id)
            .is_some_and(|engine| engine.load(&id, at, seamless).is_ok());
        self.wants_play = loaded;
        self.unloaded = !loaded;
        self.phase = match loaded {
            true => Phase::Loading,
            false => Phase::Paused,
        };
        loaded
    }

    pub fn play(&mut self) -> bool {
        if self.order.current().is_none() && self.order.rewind().is_none() {
            return false;
        }
        if self.unloaded || self.phase == Phase::Idle {
            return self.load(self.position, false);
        }
        self.wants_play = true;
        if let Some(engine) = self.active() {
            engine.play();
        }
        true
    }

    pub fn pause(&mut self) {
        self.wants_play = false;
        let live = ListenMode::of(self.order.current()).live();
        if let Some(engine) = self.active() {
            match live {
                true => engine.stop(),
                false => engine.pause(),
            }
        }
        if live || self.phase == Phase::Loading {
            self.phase = Phase::Paused;
        }
        self.unloaded |= live;
    }

    /// Drops whatever sounds and what is loaded, as when the queue ran out.
    pub fn halt(&mut self) {
        if let Some(engine) = self.active() {
            engine.stop();
        }
        self.phase = Phase::Idle;
        self.wants_play = false;
        self.position = Duration::ZERO;
        self.lined_up = None;
    }

    pub fn seek(&mut self, to: Duration) {
        self.position = to;
        if !self.unloaded
            && let Some(engine) = self.active()
        {
            engine.seek(to);
        }
    }

    /// Skips to the song after. False when the queue has run out.
    pub fn next(&mut self) -> bool {
        let moved = match self.order.advance() {
            Some(_) => true,
            None if self.repeat == Repeat::All => self.order.rewind().is_some(),
            None => false,
        };
        moved && self.load(Duration::ZERO, false)
    }

    /// Goes to the start of the song, or to the song before when it has barely begun.
    pub fn previous(&mut self) {
        if self.position > Duration::from_secs(3) || self.order.previous().is_none() {
            return self.seek(Duration::ZERO);
        }
        self.load(Duration::ZERO, false);
    }

    /// Takes back the song lined up behind this one, after a change to what follows.
    pub fn unline(&mut self) {
        if self.lined_up.take().is_some()
            && let Some(engine) = self.active()
        {
            engine.unline();
        }
    }

    /// Fetches the next song once this one nears its end.
    pub fn preload(&mut self) {
        let near = !self.duration.is_zero()
            && self.duration.saturating_sub(self.position) <= PRELOAD_BEFORE_END;
        if !near || self.repeat == Repeat::One || self.phase != Phase::Playing {
            return;
        }
        let Some(id) = self
            .order
            .upcoming()
            .next()
            .and_then(|next| next.id.clone())
        else {
            return;
        };
        if self.lined_up.as_ref() == Some(&id) || id.is_station() {
            return;
        }
        // a gapless join only happens inside one engine
        let segue = self
            .current_id()
            .is_some_and(|current| current.plays_locally() == id.plays_locally());
        if let Some(engine) = self.engine(&id)
            && engine.preload(&id, segue).is_ok()
        {
            self.lined_up = Some(id);
        }
    }

    pub fn snapshot(&self) -> Value {
        let row = |track: &Track, position: QueuePosition| json!({ "uid": self.order.uid(position), "track": wire::track(track) });
        let upcoming: Vec<_> = self
            .order
            .upcoming()
            .take(SHOWN_UPCOMING)
            .enumerate()
            .map(|(index, track)| row(track, QueuePosition::Upcoming(index)))
            .collect();
        json!({
            "event": "player",
            "phase": self.phase.id(),
            "position": wire::seconds(self.position),
            "duration": wire::seconds(self.duration),
            "track": self.order.current().map(wire::track),
            "title": self.title,
            "shuffle": self.order.shuffle(),
            "repeat": repeat_id(self.repeat),
            "upcoming": upcoming,
        })
    }
}

pub fn repeat_id(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "off",
        Repeat::All => "all",
        Repeat::One => "one",
    }
}

pub fn repeat_from(id: &str) -> Repeat {
    match id {
        "all" => Repeat::All,
        "one" => Repeat::One,
        _ => Repeat::Off,
    }
}
