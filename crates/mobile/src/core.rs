//! Ties the providers, the queue and the stores together and answers the app's requests.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use logic::live::ListenMode;
use logic::queue::{QueuePlacement, QueuePosition};
use music::connect::Repeat;
use music::equalizer::{Curve, Edit, EqualizerWriter};
use music::features::{Comments, Downloads, Radio, SkipSegments};
use music::vault::Vault;
use music::{
    Analyzer, Ask, Fraction, ItemId, LyricsProvider, LyricsQuery, Meter, MusicApi, MusicProvider,
    PlaybackConfig, PlaybackEvent, PlaybackEvents, PlaybackFactory, ProviderSession, Quality,
    RadioStation, ScanDepth, SignIn, SkipSegment, Track, TrackId, TrackKey, Transcode, Tuning,
    Unsubscribed,
};
use serde_json::{Value, json};
use storage::{Cache, Database};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::deck::{Deck, Engine, Phase, repeat_from, repeat_id};
use crate::listening::{History, Listen};
use crate::ranking;
use crate::settings::{Download, Settings, Station};
use crate::wire;

pub type Sink = Arc<dyn Fn(Value) + Send + Sync>;

const POSITION_INTERVAL: Duration = Duration::from_millis(500);
/// How much disk the cache of played songs may take.
const CACHE_LIMIT: u64 = 1024 * 1024 * 1024;
/// How long the lyrics sources have to answer.
const LYRICS_WAIT: Duration = Duration::from_secs(8);
/// How many songs may fail in a row before playback gives up.
const FAILURE_LIMIT: u8 = 5;
const NO_ENGINE: &str = "nothing to play it with, sign in first";

#[derive(Clone)]
pub struct Active {
    pub provider: Arc<dyn MusicProvider>,
    pub session: Arc<ProviderSession>,
}

/// A running sign-in: where the listener's answers go, and how to stop it.
struct Pending {
    input: mpsc::UnboundedSender<String>,
    task: AbortHandle,
}

pub struct Core {
    pub runtime: tokio::runtime::Runtime,
    sink: Sink,
    music: PathBuf,
    providers: Vec<Arc<dyn MusicProvider>>,
    local: Arc<dyn MusicProvider>,
    lyrics: Vec<Arc<dyn LyricsProvider>>,
    vault: Arc<Vault>,
    meter: Meter,
    analyzer: Analyzer,
    equalizer: Mutex<EqualizerWriter>,
    /// Taken while `deck` is held, never the other way round.
    pub settings: Mutex<Settings>,
    pub session: Mutex<Option<Active>>,
    files: Mutex<Option<Arc<ProviderSession>>>,
    sign_in: Mutex<Option<Pending>>,
    sleep: Mutex<Option<AbortHandle>>,
    pub deck: Mutex<Deck>,
    /// The listen under way. No other lock is held while it is taken.
    pub listen: Mutex<Option<Listen>>,
    pub history: Mutex<History>,
    /// The sections of the current song that are not music.
    pub segments: Mutex<Vec<SkipSegment>>,
    /// Held while listens are sent, so none goes out twice.
    pub sending: tokio::sync::Mutex<()>,
    generation: Mutex<u64>,
    /// Every song sent to the app, so it can name one by its id alone.
    known: Mutex<HashMap<String, Track>>,
}

/// Takes a lock whatever a panicking holder left, since every value here stays usable.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .with_context(|| format!("the request is missing {key}"))
}

impl Core {
    pub fn start(sink: Sink, music: PathBuf, master: Option<Vec<u8>>) -> Result<Arc<Self>> {
        env_logger::Builder::new()
            .filter_level(log::LevelFilter::Info)
            .parse_default_env()
            .try_init()
            .ok();
        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .context("cannot start the runtime")?;
        // some providers start work as they are built
        let entered = runtime.enter();

        let settings = Settings::load();
        let vault = Arc::new(Vault::standard(CACHE_LIMIT));
        match &master {
            Some(master) => vault.unlock(master),
            None => vault.stay_locked(),
        }
        let spotify = Arc::new(
            spotify::SpotifyProvider::from_env()
                .with_browser_confirmation(|| "Signed in. You can go back to the app.".to_owned()),
        );
        let providers: Vec<Arc<dyn MusicProvider>> = vec![
            Arc::new(youtube::YouTubeProvider::new()),
            spotify.clone(),
            Arc::new(tidal::TidalProvider::new()),
            Arc::new(deezer::DeezerProvider::new()),
            Arc::new(soundcloud::SoundCloudProvider::new()),
            Arc::new(apple::AppleProvider::new()),
            Arc::new(jellyfin::JellyfinProvider::new()),
            Arc::new(plex::PlexProvider::new()),
            Arc::new(subsonic::SubsonicProvider::new()),
        ];
        let local: Arc<dyn MusicProvider> = Arc::new(local::LocalProvider::new(
            dirs::cache_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("sonora"),
            Database::standard(),
            Cache::standard(),
        ));
        let http = music::tls::client();
        let lyrics: Vec<Arc<dyn LyricsProvider>> = vec![
            Arc::new(local::LocalLyrics),
            Arc::new(subsonic::SubsonicLyrics::new()),
            Arc::new(jellyfin::JellyfinLyrics::new()),
            Arc::new(plex::PlexLyrics::new()),
            Arc::new(spotify.lyrics()),
            Arc::new(youtube::YouTubeLyrics::new()),
            Arc::new(lyric_sources::lrcred::LrcRed::new(http.clone())),
            Arc::new(lyric_sources::unison::Unison::new(http.clone())),
            Arc::new(lyric_sources::lrclib::LrcLib::new(http.clone())),
            Arc::new(lyric_sources::kugou::Kugou::new(http.clone())),
            Arc::new(lyric_sources::netease::NetEase::new(http)),
        ];
        let equalizer = EqualizerWriter::new(settings.equalizer, Curve::bands(&settings.gains));
        let known = settings
            .downloads
            .iter()
            .filter_map(|kept| Some((kept.track.id.as_ref()?.to_string(), kept.track.clone())))
            .collect();
        let deck = Deck::new(settings.shuffle, repeat_from(&settings.repeat));
        drop(entered);
        let core = Arc::new(Self {
            runtime,
            sink,
            music,
            providers,
            local,
            lyrics,
            vault,
            meter: Meter::default(),
            analyzer: Analyzer::default(),
            equalizer: Mutex::new(equalizer),
            settings: Mutex::new(settings),
            session: Mutex::new(None),
            files: Mutex::new(None),
            sign_in: Mutex::new(None),
            sleep: Mutex::new(None),
            deck: Mutex::new(deck),
            listen: Mutex::default(),
            history: Mutex::new(History::load()),
            segments: Mutex::default(),
            sending: tokio::sync::Mutex::default(),
            generation: Mutex::new(0),
            known: Mutex::new(known),
        });
        if let Some(factory) = core.local.playback_factory() {
            core.start_engine(&factory, true);
        }
        Ok(core)
    }

    pub fn emit(&self, value: Value) {
        (self.sink)(value);
    }

    /// Answers one request on the runtime.
    pub fn request(self: &Arc<Self>, id: u64, request: Value) {
        let core = self.clone();
        self.runtime.spawn(async move {
            let method = request["method"].as_str().unwrap_or_default();
            let answer = match core.call(method, &request["args"]).await {
                Ok(result) => json!({ "reply": id, "result": result }),
                Err(error) => {
                    log::warn!("{method}: {error:#}");
                    json!({ "reply": id, "error": format!("{error:#}") })
                }
            };
            core.emit(answer);
        });
    }

    /// Runs one request to its answer, for a caller that is not on the runtime.
    pub fn block(self: &Arc<Self>, method: &str, args: &Value) -> Result<Value> {
        self.runtime.block_on(self.call(method, args))
    }

    async fn call(self: &Arc<Self>, method: &str, args: &Value) -> Result<Value> {
        match method {
            "state" => Ok(self.state()),
            "restore" => self.restore().await,
            "sign_in" => self.begin_sign_in(args),
            "sign_in_input" => {
                if let Some(pending) = &*lock(&self.sign_in) {
                    pending.input.send(text(args, "text")?.to_owned()).ok();
                }
                Ok(Value::Null)
            }
            "cancel_sign_in" => {
                if let Some(pending) = lock(&self.sign_in).take() {
                    pending.task.abort();
                }
                for provider in &self.providers {
                    provider.abandon();
                }
                Ok(Value::Null)
            }
            "switch" => {
                let provider = self.provider(text(args, "slug")?)?;
                let session = provider.restore().await?.context("sign in first")?;
                self.signed_in(provider, session);
                Ok(self.state())
            }
            "sign_out" => {
                let provider = self.provider(text(args, "slug")?)?;
                provider.sign_out();
                let current = lock(&self.session)
                    .as_ref()
                    .is_some_and(|active| active.provider.slug() == provider.slug());
                if current {
                    self.leave();
                }
                Ok(self.state())
            }
            "scan" => self.scan().await,
            "home" => self.home().await,
            "search" => self.search(text(args, "query")?).await,
            "library" => {
                self.library(text(args, "kind")?, args["local"] == true)
                    .await
            }
            "album" => {
                let id = text(args, "id")?;
                let mut detail = self.api(id)?.album(id).await?;
                if let Some(cover) = args["cover"].as_str().filter(|cover| !cover.is_empty()) {
                    known_cover(&mut detail, cover);
                }
                Ok(json!({
                    "item": wire::album(&detail.album),
                    "tracks": self.out(&detail.tracks),
                }))
            }
            "playlist" => {
                let id = text(args, "id")?;
                let detail = self.api(id)?.playlist(id).await?;
                Ok(json!({
                    "item": wire::playlist(&detail.playlist),
                    "tracks": self.out(&detail.tracks),
                    "more": detail.continuation,
                }))
            }
            "playlist_more" => {
                let api = self.api(text(args, "id")?)?;
                let (tracks, more) = api.playlist_continuation(text(args, "more")?).await?;
                Ok(json!({ "tracks": self.out(&tracks), "more": more }))
            }
            "artist" => {
                let id = text(args, "id")?;
                let api = self.api(id)?;
                let artist = api.artist(id).await?;
                // the page still shows without the rest of the discography
                let catalogue = api
                    .artist_catalogue(id, &artist.top_tracks)
                    .await
                    .unwrap_or_default();
                self.out(&artist.top_tracks);
                self.out(&catalogue.top_tracks);
                Ok(wire::artist_page(&artist, &catalogue))
            }
            "genres" => {
                let genres = self.streaming()?.session.api.genres().await?;
                Ok(wire::list(&genres, wire::genre))
            }
            "genre" => {
                let id = text(args, "id")?;
                let detail = self.api(id)?.genre(id).await?;
                self.learn_sections(&detail.sections);
                Ok(json!({ "name": detail.name, "sections": wire::sections(&detail.sections) }))
            }
            "save" => {
                let (id, saved) = (text(args, "id")?, args["saved"] == true);
                if self.guest() && !ItemId::read(id).is_local() {
                    return self.guest_save(text(args, "kind")?, id, saved);
                }
                let api = self.api(id)?;
                match (text(args, "kind")?, saved) {
                    ("track", _) => api.set_track_saved(id, saved).await?,
                    ("album", _) => api.set_album_saved(id, saved).await?,
                    ("artist", _) => api.set_artist_saved(id, saved).await?,
                    ("playlist", true) => api.add_playlist_to_library(id).await?,
                    ("playlist", false) => api.remove_playlist_from_library(id).await?,
                    (kind, _) => bail!("cannot save a {kind}"),
                }
                Ok(Value::Null)
            }
            "create_playlist" => {
                let name = text(args, "name")?;
                let api = match args["local"] == true {
                    true => self.local_api()?,
                    false => self.streaming()?.session.api.clone(),
                };
                Ok(json!(api.create_playlist(name).await?))
            }
            "rename_playlist" => {
                let id = text(args, "id")?;
                self.api(id)?
                    .rename_playlist(id, text(args, "name")?)
                    .await?;
                Ok(Value::Null)
            }
            "delete_playlist" => {
                let id = text(args, "id")?;
                self.api(id)?.delete_playlist(id).await?;
                Ok(Value::Null)
            }
            "add_to_playlist" => {
                let (id, track) = (text(args, "id")?, text(args, "track")?);
                self.api(id)?.add_track_to_playlist(id, track).await?;
                Ok(Value::Null)
            }
            "remove_from_playlist" => {
                let (id, track) = (text(args, "id")?, text(args, "track")?);
                self.api(id)?.remove_track_from_playlist(id, track).await?;
                Ok(Value::Null)
            }
            "lyrics" => self.lyrics_for(text(args, "id")?).await,
            "radio" => self.radio(text(args, "id")?).await,
            "download" => self.download(text(args, "id")?).await,
            "remove_download" => self.remove_download(text(args, "id")?),
            "downloads" => {
                let tracks: Vec<_> = lock(&self.settings)
                    .downloads
                    .iter()
                    .map(|kept| kept.track.clone())
                    .collect();
                Ok(self.out(&tracks))
            }
            "stations" => Ok(json!(lock(&self.settings).stations)),
            "add_station" => {
                let station = Station {
                    name: text(args, "name")?.to_owned(),
                    address: text(args, "address")?.to_owned(),
                };
                self.change(|settings| settings.stations.push(station));
                Ok(Value::Null)
            }
            "remove_station" => {
                let address = text(args, "address")?;
                self.change(|settings| settings.stations.retain(|kept| kept.address != address));
                Ok(Value::Null)
            }
            "play_station" => {
                let station = RadioStation {
                    name: text(args, "name")?.to_owned(),
                    address: text(args, "address")?.to_owned(),
                    ..RadioStation::default()
                };
                self.play(vec![station.track()], 0)
            }
            "play" => {
                let tracks = self.tracks(&args["ids"]);
                let index = args["index"].as_u64().unwrap_or(0) as usize;
                self.play(tracks, index)
            }
            "equalizer" => self.equalize(args),
            "set" => self.set(text(args, "key")?, &args["value"]),
            "sleep" => self.sleep(args["minutes"].as_f64()),
            _ => match self.extra(method, args).await {
                Some(answer) => answer,
                None => self.transport(method, args),
            },
        }
    }

    /// The requests that only move the queue or the player, which answer at once.
    fn transport(self: &Arc<Self>, method: &str, args: &Value) -> Result<Value> {
        let position = |deck: &Deck| -> Result<QueuePosition> {
            deck.order
                .position(text(args, "uid")?)
                .context("that song has left the queue")
        };
        let mut deck = lock(&self.deck);
        match method {
            "resume" => {
                if !deck.play() {
                    drop(deck);
                    self.publish();
                    bail!(NO_ENGINE);
                }
            }
            "pause" => deck.pause(),
            "next" => {
                if !deck.next() {
                    drop(deck);
                    self.run_out();
                    return Ok(Value::Null);
                }
            }
            "previous" => deck.previous(),
            "seek" => {
                let to = args["seconds"].as_f64().unwrap_or(0.).max(0.);
                deck.seek(Duration::try_from_secs_f64(to).unwrap_or_default());
            }
            "shuffle" => {
                let on = args["on"] == true;
                deck.unline();
                deck.order.set_shuffle(on);
                self.change(|settings| settings.shuffle = on);
            }
            "repeat" => {
                let mode = repeat_from(text(args, "mode")?);
                deck.unline();
                deck.repeat = mode;
                for engine in [&deck.streaming, &deck.files].into_iter().flatten() {
                    engine.player.repeat(mode);
                }
                self.change(|settings| settings.repeat = repeat_id(mode).to_owned());
            }
            "queue_add" => {
                let placement = match args["place"].as_str() {
                    Some("next") => QueuePlacement::Next,
                    _ => QueuePlacement::End,
                };
                let tracks = self.tracks(&args["ids"]);
                if deck.order.current().is_none() {
                    drop(deck);
                    return self.play(tracks, 0);
                }
                deck.unline();
                deck.order.insert(tracks, None, placement);
            }
            "queue_select" => {
                let position = position(&deck)?;
                if deck.order.select(position).is_some() {
                    deck.load(Duration::ZERO, false);
                }
            }
            "queue_remove" => {
                let position = position(&deck)?;
                deck.unline();
                deck.order.remove(position);
            }
            "queue_move" => {
                let at = |key: &str| args[key].as_u64().unwrap_or(0) as usize;
                deck.unline();
                deck.order.move_upcoming_to_gap(at("from"), at("gap"));
            }
            "queue_clear" => {
                deck.unline();
                deck.order.clear_upcoming();
            }
            _ => bail!("unknown request {method}"),
        }
        drop(deck);
        self.publish();
        Ok(Value::Null)
    }

    // Sessions

    fn provider(&self, slug: &str) -> Result<Arc<dyn MusicProvider>> {
        self.providers
            .iter()
            .find(|provider| provider.slug() == slug)
            .cloned()
            .context("there is no such service")
    }

    pub fn streaming(&self) -> Result<Active> {
        lock(&self.session).clone().context("sign in first")
    }

    fn local_api(&self) -> Result<Arc<dyn MusicApi>> {
        lock(&self.files)
            .as_ref()
            .map(|session| session.api.clone())
            .context("your files are still being read")
    }

    /// Who knows about `id`: the listener's files or the signed-in provider.
    /// Whether the service is played without an account, so it keeps no library.
    pub fn guest(&self) -> bool {
        lock(&self.session)
            .as_ref()
            .is_some_and(|active| !active.session.authenticated)
    }

    /// Likes or unlikes a song on this phone, for a listener without an account.
    fn guest_save(&self, kind: &str, id: &str, saved: bool) -> Result<Value> {
        anyhow::ensure!(
            kind == "track",
            "sign in to keep a {kind} in your library, or pin it to keep it here"
        );
        let track = match saved {
            true => Some(self.track(id)?),
            false => None,
        };
        self.change(|settings| {
            let liked = &mut settings.guest_liked;
            liked.retain(|kept| kept.id.as_ref().is_none_or(|kept| *kept != *id));
            if let Some(track) = track {
                liked.insert(0, track);
            }
        });
        Ok(Value::Null)
    }

    /// The library of a listener without an account: what was liked and heard on this phone.
    fn guest_library(&self, kind: &str) -> Result<Value> {
        let tracks = match kind {
            "liked" | "tracks" => lock(&self.settings).guest_liked.clone(),
            "recent" => lock(&self.history).recent(),
            _ => bail!("sign in to see your {kind}, or pin them to keep them here"),
        };
        Ok(self.out(&tracks))
    }

    pub fn api(&self, id: &str) -> Result<Arc<dyn MusicApi>> {
        match ItemId::read(id).is_local() {
            true => self.local_api(),
            false => Ok(self.streaming()?.session.api.clone()),
        }
    }

    fn state(&self) -> Value {
        let session = lock(&self.session).as_ref().map(|active| {
            json!({
                "slug": active.provider.slug(),
                "name": active.provider.name(),
                "account": active.session.profile.display_name,
                "avatar": active.session.profile.avatar,
                "authenticated": active.session.authenticated,
                "radio": active.session.features.has::<dyn Radio>(),
                "downloads": active.session.features.has::<Downloads>(),
                "comments": active.session.features.has::<dyn Comments>(),
                "skips": active.session.features.has::<dyn SkipSegments>(),
            })
        });
        let providers: Vec<_> = self
            .providers
            .iter()
            .map(|provider| wire::provider(provider.as_ref()))
            .collect();
        let settings = lock(&self.settings);
        json!({
            "session": session,
            "providers": providers,
            "settings": {
                "quality": settings.quality,
                "normalisation": settings.normalisation,
                "gapless": settings.gapless,
                "autoplay": settings.autoplay,
                "sponsorblock": settings.skip_segments,
                "equalizer": settings.equalizer,
                "gains": settings.gains,
            },
        })
    }

    /// Signs back in to the last provider. With no network its downloads still play.
    async fn restore(self: &Arc<Self>) -> Result<Value> {
        let core = self.clone();
        self.runtime.spawn(async move {
            if let Err(error) = core.scan().await {
                log::warn!("local: cannot read the music folder: {error:#}");
            }
        });
        let Some(slug) = lock(&self.settings).provider.clone() else {
            return Ok(self.state());
        };
        let provider = self.provider(&slug)?;
        match provider.restore().await {
            Ok(Some(session)) => self.signed_in(provider, session),
            Ok(None) => {}
            Err(error) => {
                log::warn!("session: cannot restore {slug}: {error:#}");
                if let Some(factory) = provider.offline_playback() {
                    self.start_engine(&factory, false);
                    self.revive(&slug);
                }
                return Err(error);
            }
        }
        Ok(self.state())
    }

    fn begin_sign_in(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let provider = self.provider(text(args, "slug")?)?;
        let method = match text(args, "method")? {
            "anonymous" => SignIn::Anonymous,
            "secret" => SignIn::Secret,
            "credentials" => SignIn::Credentials {
                server: text(args, "server")?.to_owned(),
                username: text(args, "username")?.to_owned(),
                password: text(args, "password")?.to_owned(),
            },
            _ => SignIn::Default,
        };
        if let Some(pending) = lock(&self.sign_in).take() {
            pending.task.abort();
        }
        let (sender, input) = mpsc::unbounded_channel();
        let core = self.clone();
        let sink = self.sink.clone();
        let task = self.runtime.spawn(async move {
            let prompt = Arc::new(move |prompt| sink(wire::prompt(&prompt)));
            match provider.sign_in(method, prompt, input).await {
                Ok(session) => {
                    core.signed_in(provider, session);
                    core.emit(json!({ "event": "signed_in" }));
                }
                Err(error) => core.emit(json!({
                    "event": "sign_in_failed",
                    "message": format!("{error:#}"),
                })),
            }
        });
        *lock(&self.sign_in) = Some(Pending {
            input: sender,
            task: task.abort_handle(),
        });
        Ok(Value::Null)
    }

    fn signed_in(self: &Arc<Self>, provider: Arc<dyn MusicProvider>, session: ProviderSession) {
        let slug = provider.slug();
        let playback = session.playback.clone();
        let before = lock(&self.session)
            .as_ref()
            .map(|active| active.provider.slug());
        if before.is_some_and(|before| before != slug) {
            self.leave();
        }
        *lock(&self.session) = Some(Active {
            provider,
            session: Arc::new(session),
        });
        self.change(|settings| settings.provider = Some(slug.to_owned()));
        self.start_engine(&playback, false);
        if before.is_none() {
            self.revive(slug);
        }
    }

    /// Puts down the signed-in provider and everything playing from it.
    fn leave(self: &Arc<Self>) {
        *lock(&self.session) = None;
        let (shuffle, repeat) = {
            let mut settings = lock(&self.settings);
            settings.provider = None;
            settings.resume = None;
            settings.save();
            (settings.shuffle, repeat_from(&settings.repeat))
        };
        let mut deck = lock(&self.deck);
        deck.halt();
        let files = deck.files.take();
        *deck = Deck::new(shuffle, repeat);
        deck.files = files;
        drop(deck);
        self.publish();
    }

    /// Brings back the queue saved for `slug`, paused where it was.
    fn revive(self: &Arc<Self>, slug: &str) {
        let saved = lock(&self.settings).resume.clone();
        let Some(saved) = saved.filter(|saved| saved.provider == slug) else {
            return;
        };
        let mut deck = lock(&self.deck);
        if !deck.order.is_empty() {
            return;
        }
        let at = Duration::try_from_secs_f32(saved.position).unwrap_or_default();
        if let Some(track) = deck.order.revive(saved) {
            deck.phase = Phase::Paused;
            deck.unloaded = true;
            deck.position = at;
            deck.duration = track.duration;
        }
        let tracks: Vec<_> = deck.order.tracks().cloned().collect();
        drop(deck);
        self.out(&tracks);
        self.publish();
    }

    async fn scan(&self) -> Result<Value> {
        std::fs::create_dir_all(&self.music).context("cannot make the music folder")?;
        let session = self
            .local
            .scan(
                vec![self.music.clone()],
                music::progress::reserve(),
                ScanDepth::Quick,
            )
            .await?;
        *lock(&self.files) = Some(Arc::new(session));
        self.emit(json!({ "event": "library" }));
        Ok(Value::Null)
    }

    // Browsing

    /// Remembers `tracks` by id and shapes them for the app.
    pub fn out(&self, tracks: &[Track]) -> Value {
        let mut known = lock(&self.known);
        for track in tracks {
            if let Some(id) = &track.id {
                known.insert(id.to_string(), track.clone());
            }
        }
        wire::list(tracks, wire::track)
    }

    fn learn_sections(&self, sections: &[music::GenreSection]) {
        for section in sections {
            self.learn_items(&section.items);
        }
    }

    fn learn_items(&self, items: &[music::GenreItem]) {
        let tracks: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                music::GenreItem::Track(track) => Some(track.clone()),
                _ => None,
            })
            .collect();
        self.out(&tracks);
    }

    pub fn track(&self, id: &str) -> Result<Track> {
        lock(&self.known)
            .get(id)
            .cloned()
            .context("that song is not known any more")
    }

    pub fn tracks(&self, ids: &Value) -> Vec<Track> {
        let known = lock(&self.known);
        ids.as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| known.get(id.as_str()?).cloned())
            .collect()
    }

    /// The front page. A provider may send it in stretches, which are all gathered first.
    pub(crate) async fn home(&self) -> Result<Value> {
        let mut pages = self.streaming()?.session.api.home_paged().await?;
        let mut all = Vec::new();
        while let Some(page) = pages.recv().await {
            let feed = match page {
                Ok(feed) => feed,
                // what already came is worth showing
                Err(error) if !all.is_empty() => {
                    log::warn!("home: the rest did not come: {error:#}");
                    break;
                }
                Err(error) => return Err(error),
            };
            self.learn_items(&feed.listen_again);
            self.learn_sections(&feed.sections);
            if let Some(picks) = &feed.quick_picks {
                self.out(picks);
            }
            if let Value::Array(sections) = wire::home(&feed) {
                all.extend(sections);
            }
        }
        Ok(Value::Array(all))
    }

    async fn search(&self, query: &str) -> Result<Value> {
        let found = self.streaming()?.session.api.search_all(query).await;
        if found.is_failed() {
            return Err(found.tracks.err().context("the search failed")?);
        }
        let tracks = found.tracks.unwrap_or_default();
        let albums = found.albums.unwrap_or_default();
        let playlists = found.playlists.unwrap_or_default();
        let artists = ranking::artists(found.artists.unwrap_or_default(), &tracks, query);
        let order = ranking::order(query, &tracks, &artists, &albums);
        Ok(json!({
            "order": order,
            "tracks": self.out(&tracks),
            "albums": wire::list(&albums, wire::album),
            "artists": wire::list(&artists, wire::artist),
            "playlists": wire::list(&playlists, wire::playlist),
        }))
    }

    async fn library(&self, kind: &str, local: bool) -> Result<Value> {
        if !local && self.guest() {
            return self.guest_library(kind);
        }
        let session = match local {
            true => lock(&self.files).clone(),
            false => Some(self.streaming()?.session),
        };
        let session = session.context("your files are still being read")?;
        let (api, whole) = (&session.api, session.shape.is_catalog());
        Ok(match kind {
            "liked" => self.out(&api.saved_tracks().await?),
            "tracks" if whole => self.out(&api.all_tracks().await?),
            "tracks" => self.out(&api.saved_tracks().await?),
            "albums" if whole => wire::list(&api.all_albums().await?, wire::album),
            "albums" => wire::list(&api.saved_albums().await?, wire::album),
            "artists" if whole => wire::list(&api.all_artists().await?, wire::artist),
            "artists" => wire::list(&api.saved_artists().await?, wire::artist),
            "playlists" => wire::list(&api.playlists().await?, wire::playlist),
            "recent" => self.out(&api.recently_played().await?),
            _ => bail!("there is no {kind} library"),
        })
    }

    async fn lyrics_for(&self, id: &str) -> Result<Value> {
        let track = self.track(id)?;
        let source = match track.id.as_ref().is_some_and(TrackId::is_local) {
            true => Some(("local", "local")),
            false => lock(&self.session)
                .as_ref()
                .map(|active| (active.provider.slug(), active.provider.kind())),
        };
        let query = LyricsQuery {
            title: track.name.clone(),
            artist: track.artists.to_string(),
            album: Some(track.album.to_string()).filter(|album| !album.is_empty()),
            duration: track.duration,
            track: source.map(|(provider, kind)| TrackKey {
                provider,
                kind,
                id: id.to_owned(),
            }),
        };
        let (sender, mut replies) = mpsc::unbounded_channel();
        let gather = tokio::spawn(logic::lyrics::gather(
            self.lyrics.clone(),
            query.clone(),
            sender,
        ));
        let mut hits = Vec::new();
        tokio::time::timeout(LYRICS_WAIT, async {
            while let Some((_, found)) = replies.recv().await {
                hits.extend(found);
            }
        })
        .await
        .ok();
        gather.abort();
        let priority: Vec<_> = self
            .lyrics
            .iter()
            .map(|source| source.name().to_owned())
            .collect();
        // romanising loads dictionaries, too slow for the runtime's threads
        let ranked = tokio::task::spawn_blocking(move || {
            logic::lyrics::ordered(&query, hits, &priority, false)
        })
        .await
        .context("cannot rank the lyrics")?;
        Ok(ranked.first().map_or(Value::Null, wire::lyrics))
    }

    // Playing

    pub fn play(self: &Arc<Self>, tracks: Vec<Track>, index: usize) -> Result<Value> {
        self.out(&tracks);
        let mut deck = lock(&self.deck);
        deck.failures = 0;
        deck.order
            .start(tracks, index, None)
            .context("that song cannot be played")?;
        let loaded = deck.load(Duration::ZERO, false);
        drop(deck);
        self.publish();
        match loaded {
            true => Ok(Value::Null),
            false => bail!(NO_ENGINE),
        }
    }

    pub async fn similar(&self, id: &str) -> Result<Vec<Track>> {
        let radio = self
            .streaming()?
            .session
            .features
            .get::<dyn Radio>()
            .context("this service has no radio")?;
        let (tracks, _) = radio.track_radio(id, None).await?;
        self.out(&tracks);
        Ok(tracks)
    }

    async fn radio(self: &Arc<Self>, id: &str) -> Result<Value> {
        let seed = self.track(id)?;
        let mut tracks = self.similar(id).await?;
        tracks.retain(|track| !track.has_id(id));
        tracks.insert(0, seed);
        self.play(tracks, 0)
    }

    /// The queue has nothing after the current song: similar songs follow when the listener
    /// wants them, and otherwise playback ends.
    fn run_out(self: &Arc<Self>) {
        let last = lock(&self.deck).current_id().cloned();
        // a radio goes on whatever autoplay says
        let radio = lock(&self.deck).order.context_origin().map(String::as_str) == Some("radio");
        let seed = match lock(&self.settings).autoplay || radio {
            true => last.as_ref().and_then(TrackId::provider).map(str::to_owned),
            false => None,
        };
        let core = self.clone();
        self.runtime.spawn(async move {
            let tracks = match &seed {
                Some(seed) => core.similar(seed).await.unwrap_or_default(),
                None => Vec::new(),
            };
            let mut deck = lock(&core.deck);
            // the listener may have moved on while the radio was fetched
            if deck.current_id() != last.as_ref() || deck.order.has_next() {
                return;
            }
            let heard = deck.order.ids();
            let fresh: Vec<_> = tracks
                .into_iter()
                .filter(|track| track.id.as_ref().is_some_and(|id| !heard.contains(id)))
                .collect();
            if !fresh.is_empty() {
                deck.order.extend_context(fresh, "radio".to_owned());
            }
            if !deck.next() {
                deck.halt();
                deck.order.finish();
            }
            drop(deck);
            core.publish();
        });
    }

    fn tuning(&self) -> Tuning {
        let settings = lock(&self.settings);
        Tuning {
            normalisation: settings.normalisation,
            gapless: settings.gapless,
            ask: Ask {
                quality: Quality::from_id(&settings.quality).unwrap_or(Quality::High),
                transcode: Transcode::default(),
            },
        }
    }

    /// Starts an engine in place of the one before it, and listens to it.
    fn start_engine(self: &Arc<Self>, factory: &Arc<dyn PlaybackFactory>, local: bool) {
        let config = PlaybackConfig {
            tuning: self.tuning(),
            position_interval: POSITION_INTERVAL,
            gain: 1.,
            equalizer: lock(&self.equalizer).reader(),
            meter: self.meter.clone(),
            analyzer: self.analyzer.clone(),
            vault: Some(self.vault.clone()),
        };
        let generation = {
            let mut generation = lock(&self.generation);
            *generation += 1;
            *generation
        };
        let (player, mut events): (_, Box<dyn PlaybackEvents>) = factory.start(config);
        {
            let mut deck = lock(&self.deck);
            player.repeat(deck.repeat);
            let engine = Some(Engine { player, generation });
            match local {
                true => deck.files = engine,
                false => deck.streaming = engine,
            }
            // whatever the last engine held went with it
            if deck
                .current_id()
                .is_some_and(|id| id.plays_locally() == local)
            {
                deck.unloaded = true;
                deck.phase = Phase::Paused;
            }
        }
        let core = Arc::downgrade(self);
        self.runtime.spawn(async move {
            while let Some(event) = events.next().await {
                let Some(core) = core.upgrade() else {
                    return;
                };
                core.heard(event, local, generation);
            }
        });
    }

    /// Applies what an engine reports, unless it speaks of a song or a load already left behind.
    fn heard(self: &Arc<Self>, event: PlaybackEvent, local: bool, generation: u64) {
        let mut deck = lock(&self.deck);
        let engine = match local {
            true => &deck.files,
            false => &deck.streaming,
        };
        if engine.as_ref().map(|engine| engine.generation) != Some(generation) {
            return;
        }
        if let PlaybackEvent::OutputChanged { heard } = event {
            let playing = deck.wants_play;
            let position = deck.position;
            drop(deck);
            return self.reopen(local, heard.map_or(position, |(_, at)| at), playing);
        }
        let current = deck.current_id();
        if current.is_none_or(|id| id.plays_locally() != local)
            || event.id().is_some_and(|id| Some(id) != current)
        {
            return;
        }
        match event {
            PlaybackEvent::Loading { at, .. } => {
                deck.phase = Phase::Loading;
                deck.position = at;
            }
            PlaybackEvent::Playing { at, .. } => {
                // the listener may have paused while it loaded
                if !deck.wants_play {
                    return;
                }
                deck.phase = Phase::Playing;
                deck.position = at;
                deck.failures = 0;
                deck.unloaded = false;
            }
            PlaybackEvent::Paused { at, .. } => {
                deck.phase = Phase::Paused;
                deck.position = at;
                drop(deck);
                self.remember();
                return self.publish();
            }
            PlaybackEvent::Seeked { at, .. } => deck.position = at,
            PlaybackEvent::Position { at, .. } => {
                deck.position = at;
                deck.preload();
                if let Some(end) = self.skip_from(at, deck.duration) {
                    deck.seek(end);
                }
                drop(deck);
                self.follow();
                return self.emit(json!({ "event": "position", "position": wire::seconds(at) }));
            }
            PlaybackEvent::Length { duration, .. } if !duration.is_zero() => {
                deck.duration = duration;
            }
            PlaybackEvent::Titled { title, .. } => deck.title = title,
            PlaybackEvent::Ended { .. } => {
                let live = ListenMode::of(deck.order.current()).live();
                deck.position = Duration::ZERO;
                let moved = match deck.repeat {
                    Repeat::One if !live => deck.load(Duration::ZERO, true),
                    Repeat::All if deck.order.ahead() == 0 => {
                        deck.order.rewind().is_some() && deck.load(Duration::ZERO, true)
                    }
                    _ => deck.order.advance().is_some() && deck.load(Duration::ZERO, true),
                };
                drop(deck);
                // a song on repeat is heard anew each time
                *lock(&self.listen) = None;
                if !moved {
                    self.run_out();
                }
                self.remember();
                return self.publish();
            }
            PlaybackEvent::Unavailable { timed_out, .. } => {
                let name = deck.order.current().map(|track| track.name.clone());
                deck.failures += 1;
                let moved = deck.failures < FAILURE_LIMIT
                    && deck.wants_play
                    && deck.order.advance().is_some()
                    && deck.load(Duration::ZERO, false);
                if !moved {
                    deck.phase = Phase::Paused;
                    deck.wants_play = false;
                    deck.unloaded = true;
                }
                drop(deck);
                self.notice(&match (timed_out, name) {
                    (true, _) => "The service took too long to answer.".to_owned(),
                    (false, Some(name)) => format!("Can't play {name}."),
                    (false, None) => "Can't play that song.".to_owned(),
                });
                return self.publish();
            }
            PlaybackEvent::Throttled { .. } => {
                return self.stuck(deck, "The service is limiting requests. Try again soon.");
            }
            PlaybackEvent::Refused => {
                return self.stuck(deck, "The service refused to play this.");
            }
            PlaybackEvent::Gated => return self.stuck(deck, "Sign in to play this."),
            PlaybackEvent::Unsubscribed { upgrade } => {
                return self.stuck(deck, &Unsubscribed { upgrade }.to_string());
            }
            PlaybackEvent::Blocked => {
                return self.stuck(deck, "The service refuses this network.");
            }
            _ => return,
        }
        drop(deck);
        self.publish();
    }

    /// Leaves the current song paused and says why it does not play.
    fn stuck(self: &Arc<Self>, mut deck: MutexGuard<'_, Deck>, why: &str) {
        deck.phase = Phase::Paused;
        deck.wants_play = false;
        deck.unloaded = true;
        drop(deck);
        self.notice(why);
        self.publish();
    }

    pub fn notice(&self, text: &str) {
        self.emit(json!({ "event": "notice", "text": text }));
    }

    /// Replaces an engine whose output went away, and carries on where it was.
    fn reopen(self: &Arc<Self>, local: bool, at: Duration, playing: bool) {
        let factory = match local {
            true => self.local.playback_factory(),
            false => lock(&self.session)
                .as_ref()
                .map(|active| active.session.playback.clone()),
        };
        let Some(factory) = factory else {
            return;
        };
        self.start_engine(&factory, local);
        let mut deck = lock(&self.deck);
        if deck
            .current_id()
            .is_some_and(|id| id.plays_locally() == local)
        {
            deck.position = at;
            if playing {
                deck.load(at, false);
            }
        }
        drop(deck);
        self.publish();
    }

    /// Tells the app what plays and what follows.
    pub fn publish(self: &Arc<Self>) {
        self.follow();
        let snapshot = lock(&self.deck).snapshot();
        self.emit(snapshot);
    }

    /// Saves the queue for the next launch.
    fn remember(&self) {
        let Some(slug) = lock(&self.session)
            .as_ref()
            .map(|active| active.provider.slug())
        else {
            return;
        };
        let resume = {
            let deck = lock(&self.deck);
            deck.order.record(slug).map(|mut resume| {
                resume.position = deck.position.as_secs_f32();
                resume
            })
        };
        self.change(|settings| settings.resume = resume);
    }

    // Settings

    pub fn change(&self, edit: impl FnOnce(&mut Settings)) {
        let mut settings = lock(&self.settings);
        edit(&mut settings);
        settings.save();
    }

    fn set(&self, key: &str, value: &Value) -> Result<Value> {
        match key {
            "quality" => {
                let quality = value.as_str().unwrap_or("high").to_owned();
                self.change(|settings| settings.quality = quality);
            }
            "normalisation" => self.change(|settings| settings.normalisation = *value == true),
            "gapless" => self.change(|settings| settings.gapless = *value == true),
            "sponsorblock" => self.change(|settings| settings.skip_segments = *value == true),
            "autoplay" => self.change(|settings| settings.autoplay = *value == true),
            _ => bail!("there is no {key} setting"),
        }
        let tuning = self.tuning();
        let deck = lock(&self.deck);
        for engine in [&deck.streaming, &deck.files].into_iter().flatten() {
            engine.player.retune(tuning);
        }
        Ok(Value::Null)
    }

    fn equalize(&self, args: &Value) -> Result<Value> {
        let enabled = args["enabled"] == true;
        let gains: Vec<f64> = args["gains"]
            .as_array()
            .context("the request is missing gains")?
            .iter()
            .map(|gain| gain.as_f64().unwrap_or(0.))
            .collect();
        let mut equalizer = lock(&self.equalizer);
        equalizer.set_enabled(enabled);
        equalizer.set_curve(Curve::bands(&gains), Edit::Glide);
        drop(equalizer);
        self.change(|settings| {
            settings.equalizer = enabled;
            settings.gains = gains;
        });
        Ok(Value::Null)
    }

    /// Pauses after `minutes`, or calls that off.
    fn sleep(self: &Arc<Self>, minutes: Option<f64>) -> Result<Value> {
        let mut sleep = lock(&self.sleep);
        if let Some(task) = sleep.take() {
            task.abort();
        }
        let wait = minutes
            .filter(|minutes| *minutes > 0.)
            .and_then(|minutes| Duration::try_from_secs_f64(minutes * 60.).ok());
        if let Some(wait) = wait {
            let core = self.clone();
            let task = self.runtime.spawn(async move {
                tokio::time::sleep(wait).await;
                lock(&core.deck).pause();
                core.publish();
            });
            *sleep = Some(task.abort_handle());
        }
        Ok(Value::Null)
    }

    // Downloads

    pub async fn download(&self, id: &str) -> Result<Value> {
        let track = self.track(id)?;
        let slug = self.streaming()?.provider.slug();
        let track_id = track.id.clone().context("that song has no id")?;
        let fetch = {
            let deck = lock(&self.deck);
            let engine = deck.streaming.as_ref().context("sign in first")?;
            engine.player.download(&track_id, Fraction::default())
        };
        fetch.await?;
        self.change(|settings| {
            settings.downloads.retain(|kept| !kept.track.has_id(id));
            settings.downloads.push(Download {
                provider: slug.to_owned(),
                track,
            });
        });
        self.emit(json!({ "event": "library" }));
        Ok(Value::Null)
    }

    fn remove_download(&self, id: &str) -> Result<Value> {
        if let Some(engine) = &lock(&self.deck).streaming {
            engine.player.discard(&TrackId::from(id));
        }
        self.change(|settings| settings.downloads.retain(|kept| !kept.track.has_id(id)));
        self.emit(json!({ "event": "library" }));
        Ok(Value::Null)
    }
}

/// Puts the cover the app already showed for an album on its page and its songs. A YouTube
/// album page names the artist's picture first, and the library reading it takes that one.
fn known_cover(detail: &mut music::AlbumDetail, cover: &str) {
    let read = detail.album.cover.clone();
    let read_large = detail.album.cover_large.clone();
    for track in &mut detail.tracks {
        let shown = track.cover.as_deref();
        if shown.is_none() || shown == read.as_deref() || shown == read_large.as_deref() {
            track.cover = Some(cover.into());
        }
    }
    detail.album.cover = Some(cover.to_owned());
    detail.album.cover_large = Some(cover.to_owned());
}
