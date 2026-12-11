//! What the core offers around playing: related songs, the search history, listening history,
//! scrobbling, song details and comments.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use logic::live::ListenMode;
use logic::station;
use music::features::{CollectionRadio, Comments, DownloadGap, Radio, SkipSegments};
use music::{MediaKind, RadioSeed, SkipSegment, Track, TrackId};
use scrobble::{Rejected, Secret, Service, Threshold};
use serde_json::{Value, json};

use crate::core::{Core, lock, text};
use crate::deck::Phase;
use crate::listening::Listen;
use crate::wire;

/// How many songs picked in search are remembered.
const KEPT_SEARCHES: usize = 30;
/// How many of the most played songs are listed.
const SHOWN_TOP: usize = 100;
/// How many comments a song's page is sent.
const SHOWN_COMMENTS: usize = 60;

/// The scrobbling services that link with something typed. The others send a browser back to
/// the computer they run on, which a phone does not allow.
fn services() -> Vec<Arc<dyn Service>> {
    scrobble::services()
        .into_iter()
        .filter(|service| service_name(service.id()).is_some())
        .collect()
}

fn service_name(id: &str) -> Option<&'static str> {
    match id {
        "listenbrainz" => Some("ListenBrainz"),
        "maloja" => Some("Maloja"),
        "tealfm" => Some("teal.fm"),
        _ => None,
    }
}

fn service(id: &str) -> Result<Arc<dyn Service>> {
    services()
        .into_iter()
        .find(|service| service.id() == id)
        .context("there is no such scrobbling service")
}

/// How long a song plays before the history shows it.
const NOTED_AFTER: Duration = Duration::from_secs(30);

impl Core {
    /// The requests this part of the core answers, or `None` for one it does not know.
    pub fn extra<'a>(
        self: &'a Arc<Self>,
        method: &'a str,
        args: &'a Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Result<Value>>> + Send + 'a>>
    {
        Box::pin(self.answer_extra(method, args))
    }

    async fn answer_extra(self: &Arc<Self>, method: &str, args: &Value) -> Option<Result<Value>> {
        Some(match method {
            "play_related" => self.play_related(args),
            "collection_radio" => self.collection_radio(args).await,
            "searched" => {
                let tracks = lock(&self.settings).searched.clone();
                Ok(self.out(&tracks))
            }
            "forget_searched" => {
                let id = args["id"].as_str();
                self.change(|settings| {
                    settings
                        .searched
                        .retain(|track| id.is_some_and(|id| !track.has_id(id)));
                });
                Ok(Value::Null)
            }
            "history" => {
                let tracks = lock(&self.history).recent();
                Ok(self.out(&tracks))
            }
            "top" => {
                let tracks = lock(&self.history).top(SHOWN_TOP);
                Ok(self.out(&tracks))
            }
            "clear_history" => {
                let mut history = lock(&self.history);
                history.plays.clear();
                history.save();
                Ok(Value::Null)
            }
            "liked_ids" => self.liked_ids().await,
            "song" => self.song(args).await,
            "comments" => self.comments(args).await,
            "album_related" => self.album_related(args).await,
            "share" => self.share(args),
            "download_all" => self.download_all(args),
            "scrobblers" => Ok(Self::scrobblers()),
            "link_scrobbler" => self.link_scrobbler(args).await,
            "unlink_scrobbler" => text(args, "id").map(|id| {
                scrobble::forget(id);
                let mut history = lock(&self.history);
                history.pending.retain(|waiting| waiting.service != id);
                history.save();
                Self::scrobblers()
            }),
            _ => return self.picks(method, args).await,
        })
    }

    // Related songs

    /// Plays one song at once and lines up songs like it behind it.
    fn play_related(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "id")?.to_owned();
        let seed = self.track(&id)?;
        if args["searched"] == true {
            let picked = seed.clone();
            self.change(|settings| {
                settings.searched.retain(|track| !track.has_id(&id));
                settings.searched.insert(0, picked);
                settings.searched.truncate(KEPT_SEARCHES);
            });
        }
        self.play(vec![seed.clone()], 0)?;
        let core = self.clone();
        self.runtime.spawn(async move {
            match core.related(&seed).await {
                Ok(tracks) => core.line_up(&seed, tracks),
                Err(error) => log::warn!("related: nothing like that song: {error:#}"),
            }
        });
        Ok(Value::Null)
    }

    /// The radio of a song, or more by its artist where the service has no radio of it.
    async fn related(self: &Arc<Self>, seed: &Track) -> Result<Vec<Track>> {
        let id = seed
            .id
            .as_ref()
            .and_then(TrackId::provider)
            .context("only a service's songs have related ones")?;
        match self.similar(id).await {
            Ok(tracks) if !tracks.is_empty() => Ok(tracks),
            tried => {
                let Some(artist) = seed.artist_refs.iter().find_map(|it| it.id.as_ref()) else {
                    return tried;
                };
                let artist = &artist.to_string();
                let tracks = self.api(artist)?.artist_tracks(artist).await?;
                self.out(&tracks);
                Ok(tracks)
            }
        }
    }

    /// Queues what `tracks` adds behind `seed`, unless the listener has moved on from it.
    fn line_up(self: &Arc<Self>, seed: &Track, mut tracks: Vec<Track>) {
        let mut deck = lock(&self.deck);
        if deck.current_id() != seed.id.as_ref() {
            return;
        }
        station::unheard(&mut tracks, &deck.order.ids());
        deck.unline();
        deck.order.extend_context(tracks, "radio".to_owned());
        drop(deck);
        self.publish();
    }

    async fn collection_radio(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "id")?.to_owned();
        let seed = match text(args, "kind")? {
            "album" => RadioSeed::Album,
            "playlist" => RadioSeed::Playlist,
            "artist" => RadioSeed::Artist,
            kind => bail!("there is no radio of a {kind}"),
        };
        let session = self.streaming()?.session;
        let radio = session
            .features
            .get::<dyn Radio>()
            .context("this service has no radio")?;
        let native = session.features.get::<dyn CollectionRadio>();
        let api = session.api.clone();
        let (tracks, next) = station::collection_radio(
            api.as_ref(),
            radio.as_ref(),
            native.as_deref(),
            seed,
            &id,
            None,
        )
        .await?;
        let opener = tracks
            .first()
            .cloned()
            .context("the radio came back empty")?;
        self.play(tracks, 0)?;
        let core = self.clone();
        self.runtime.spawn(async move {
            let more = station::collection_radio(
                api.as_ref(),
                radio.as_ref(),
                native.as_deref(),
                seed,
                &id,
                next.as_ref(),
            );
            if next.is_none() {
                return;
            }
            match more.await {
                Ok((tracks, _)) => {
                    core.out(&tracks);
                    core.line_up(&opener, tracks);
                }
                Err(error) => log::warn!("radio: the rest did not come: {error:#}"),
            }
        });
        Ok(Value::Null)
    }

    // Listening

    /// Keeps count of what is being heard, after anything about playback changed.
    pub fn follow(self: &Arc<Self>) {
        let (now, playing, live) = {
            let deck = lock(&self.deck);
            let now = deck
                .order
                .current_uid()
                .zip(deck.order.current())
                .map(|(uid, track)| (uid.to_owned(), track.clone()));
            let live = ListenMode::of(deck.order.current()).live();
            (now, deck.phase == Phase::Playing, live)
        };
        let mut listen = lock(&self.listen);
        // a station's songs are only what it says they are
        let Some((uid, track)) = now.filter(|_| !live) else {
            *listen = None;
            return;
        };
        if listen.as_ref().is_none_or(|listen| listen.uid != uid) {
            if !playing {
                *listen = None;
                return;
            }
            *listen = Some(Listen::new(&uid, track.clone()));
            self.began(&track);
        }
        let Some(listen) = listen.as_mut() else {
            return;
        };
        let heard = listen.tick(playing);
        let play = listen.play();
        let earned = play.earned(heard, Threshold::default());
        let at = listen.started;
        // the history shows a song once it has had a fair hearing, well before it counts as a
        // play for the services
        if !listen.noted && (heard >= NOTED_AFTER || earned) {
            listen.noted = true;
            let slug = match listen.track.id.as_ref().is_some_and(TrackId::plays_locally) {
                true => None,
                false => lock(&self.session)
                    .as_ref()
                    .map(|active| active.provider.slug().to_owned()),
            };
            let mut history = lock(&self.history);
            history.add(listen.track.clone(), at, slug);
            history.save();
        }
        if listen.counted || !earned {
            return;
        }
        listen.counted = true;
        {
            let mut history = lock(&self.history);
            for service in services() {
                if scrobble::load(service.id()).linked() {
                    history.wait(service.id(), play.clone());
                }
            }
            history.save();
        }
        let id = listen.track.id.as_ref().and_then(TrackId::provider);
        let reported = id.map(str::to_owned).zip(self.streaming().ok());
        let core = self.clone();
        self.runtime.spawn(async move {
            if let Some((id, active)) = reported
                && let Err(error) = active.session.api.played(&id, at).await
            {
                log::warn!("listening: the service did not take the listen: {error:#}");
            }
            core.send_listens().await;
        });
    }

    /// A song began: its service hears of it, and what is not music in it is looked up.
    fn began(self: &Arc<Self>, track: &Track) {
        *lock(&self.segments) = Vec::new();
        let Some(id) = track.id.as_ref().and_then(TrackId::provider) else {
            return;
        };
        let Ok(active) = self.streaming() else {
            return;
        };
        let id = id.to_owned();
        let skips = match lock(&self.settings).skip_segments {
            true => active.session.features.get::<dyn SkipSegments>(),
            false => None,
        };
        let core = self.clone();
        self.runtime.spawn(async move {
            if let Err(error) = active.session.api.report_play(&id, None).await {
                log::warn!("listening: the service was not told of the play: {error:#}");
            }
            let Some(skips) = skips else {
                return;
            };
            match skips.skip_segments(&id).await {
                Ok(found) => {
                    let deck = lock(&core.deck);
                    if deck.current_id().and_then(TrackId::provider) == Some(id.as_str()) {
                        *lock(&core.segments) = found;
                    }
                }
                Err(error) => log::warn!("skips: cannot look them up: {error:#}"),
            }
        });
    }

    /// The end of the section to skip at `at`, which is only ever skipped once.
    pub fn skip_from(&self, at: Duration, duration: Duration) -> Option<Duration> {
        let mut segments = lock(&self.segments);
        let inside = |segment: &SkipSegment| {
            segment.start <= at && at < segment.end && segment.matches_duration(duration)
        };
        let index = segments.iter().position(inside)?;
        Some(segments.remove(index).end)
    }

    /// Sends the waiting listens, and leaves those a service could not be reached for.
    async fn send_listens(&self) {
        let _one_at_a_time = self.sending.lock().await;
        for service in services() {
            let account = scrobble::load(service.id());
            if !account.linked() {
                continue;
            }
            loop {
                let plays: Vec<_> = lock(&self.history)
                    .pending
                    .iter()
                    .filter(|waiting| waiting.service == service.id())
                    .take(service.batch().max(1))
                    .map(|waiting| waiting.play.clone())
                    .collect();
                if plays.is_empty() {
                    break;
                }
                if let Err(error) = service.scrobble(&account, &plays).await {
                    log::warn!("scrobble: {}: {error:#}", service.id());
                    if !Rejected::in_error(&error) {
                        break;
                    }
                }
                let mut left = plays.len();
                let mut history = lock(&self.history);
                history.pending.retain(|waiting| {
                    let sent = left > 0 && waiting.service == service.id();
                    left -= usize::from(sent);
                    !sent
                });
                history.save();
            }
        }
    }

    fn scrobblers() -> Value {
        let rows: Vec<_> = services()
            .iter()
            .map(|service| {
                let account = scrobble::load(service.id());
                json!({
                    "id": service.id(),
                    "name": service_name(service.id()),
                    "linked": account.linked(),
                    "account": account.name,
                    "link": match service.link() {
                        scrobble::Link::Server => "server",
                        scrobble::Link::Password => "password",
                        _ => "token",
                    },
                    "signup": service.signup(),
                })
            })
            .collect();
        json!(rows)
    }

    async fn link_scrobbler(&self, args: &Value) -> Result<Value> {
        let service = service(text(args, "id")?)?;
        let first = text(args, "first")?.to_owned();
        let second = text(args, "second")?.to_owned();
        let secret = match service.link() {
            scrobble::Link::Server => Secret::Server {
                url: first,
                key: second,
            },
            scrobble::Link::Password => Secret::Password {
                identifier: first,
                password: second,
            },
            _ => Secret::Token {
                token: second,
                server: first,
            },
        };
        let account = service.connect(secret).await?;
        scrobble::store(service.id(), &account)?;
        Ok(Self::scrobblers())
    }

    // Details

    async fn liked_ids(&self) -> Result<Value> {
        if self.guest() {
            let liked = lock(&self.settings).guest_liked.clone();
            let ids = liked
                .iter()
                .filter_map(|track| Some(track.id.as_ref()?.to_string()));
            return Ok(json!(ids.collect::<Vec<_>>()));
        }
        let mut pages = self.streaming()?.session.api.saved_tracks_paged().await?;
        let mut ids = Vec::new();
        while let Some(page) = pages.recv().await {
            let page = page?;
            ids.extend(
                page.items
                    .iter()
                    .filter_map(|track| Some(track.id.as_ref()?.to_string())),
            );
        }
        Ok(json!(ids))
    }

    async fn song(&self, args: &Value) -> Result<Value> {
        let id = text(args, "id")?;
        let track = self.track(id)?;
        let api = self.api(id)?;
        let (credits, notes) = tokio::join!(api.credits(id), api.track_notes(id));
        let credits = credits.unwrap_or_else(|error| {
            log::warn!("song: no credits: {error:#}");
            Vec::new()
        });
        let notes = notes.unwrap_or_default();
        Ok(json!({
            "credits": credits.iter().map(|credit| json!({
                "name": credit.name,
                "role": credit.role,
            })).collect::<Vec<_>>(),
            "description": notes.description,
            "label": notes.label,
            "likes": notes.engagement.likes,
            "plays": track.meta.playcount,
            "genres": track.genres,
            "bpm": track.meta.bpm,
        }))
    }

    async fn comments(&self, args: &Value) -> Result<Value> {
        let track = self.track(text(args, "id")?)?;
        let feature = self
            .streaming()?
            .session
            .features
            .get::<dyn Comments>()
            .context("this service has no comments")?;
        let mut pages = feature.comments(&track).await?;
        let mut all = Vec::new();
        while all.len() < SHOWN_COMMENTS
            && let Some(page) = pages.recv().await
        {
            all.extend(page?.items);
        }
        let shown: Vec<_> = all
            .iter()
            .take(SHOWN_COMMENTS)
            .map(|comment| {
                json!({
                    "author": comment.author.name,
                    "avatar": comment.author.avatar,
                    "body": comment.body,
                    "at": comment.at.map(wire::seconds),
                    "likes": comment.likes,
                    "reply": comment.parent.is_some(),
                })
            })
            .collect();
        Ok(json!(shown))
    }

    async fn album_related(&self, args: &Value) -> Result<Value> {
        let id = text(args, "id")?;
        let catalogue = self
            .api(id)?
            .album_catalogue(id, args["artist"].as_str())
            .await?;
        Ok(wire::list(&catalogue.also_like, wire::album))
    }

    fn share(&self, args: &Value) -> Result<Value> {
        let id = text(args, "id")?;
        let kind = match text(args, "kind")? {
            "album" => MediaKind::Album,
            "artist" => MediaKind::Artist,
            "playlist" => MediaKind::Playlist,
            _ => MediaKind::Track,
        };
        Ok(json!(self.api(id)?.share_url(kind, id)))
    }

    /// Downloads songs one after another, at the pace the service asks for.
    fn download_all(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let gap = self
            .streaming()?
            .session
            .features
            .get::<DownloadGap>()
            .map(|gap| gap.0)
            .unwrap_or_default();
        let kept: Vec<_> = lock(&self.settings)
            .downloads
            .iter()
            .filter_map(|kept| kept.track.id.clone())
            .collect();
        let ids: Vec<_> = self
            .tracks(&args["ids"])
            .into_iter()
            .filter_map(|track| track.id)
            .filter(|id| id.provider().is_some() && !kept.contains(id))
            .collect();
        let core = self.clone();
        self.runtime.spawn(async move {
            let mut done = 0;
            for id in &ids {
                match core.download(&id.to_string()).await {
                    Ok(_) => done += 1,
                    Err(error) => log::warn!("download: {error:#}"),
                }
                tokio::time::sleep(gap).await;
            }
            core.notice(&match ids.len() {
                0 => "Already downloaded.".to_owned(),
                all => format!("Downloaded {done} of {all} songs."),
            });
        });
        Ok(Value::Null)
    }
}
