//! The JSON shapes the Swift side reads. Durations are seconds.

use std::time::Duration;

use music::{
    Album, Artist, ArtistCatalogue, Genre, GenreItem, GenreSection, HomeFeed, Lyrics, LyricsHit,
    MusicProvider, Playlist, SavedArtist, SignIn, SignInPrompt, Track,
};
use serde_json::{Value, json};

pub fn seconds(duration: Duration) -> f64 {
    duration.as_secs_f64()
}

pub fn list<T>(items: &[T], each: fn(&T) -> Value) -> Value {
    Value::Array(items.iter().map(each).collect())
}

/// What makes a copy of a cover sized for its use from each provider's image server. Each
/// answers only for its own provider's addresses.
const THUMBNAILS: [fn(&str, u32) -> Option<String>; 8] = [
    spotify::SpotifyProvider::thumbnail_at,
    apple::AppleProvider::thumbnail_at,
    youtube::YouTubeProvider::thumbnail_at,
    tidal::TidalProvider::thumbnail_at,
    deezer::DeezerProvider::thumbnail_at,
    jellyfin::JellyfinProvider::thumbnail_at,
    plex::PlexProvider::thumbnail_at,
    subsonic::SubsonicProvider::thumbnail_at,
];
/// The widest a cover is drawn in a list or a shelf, and on a page of its own, in pixels.
const SMALL: u32 = 450;
const LARGE: u32 = 1000;

fn cover(url: Option<&str>, edge: u32) -> Option<String> {
    let url = url?;
    THUMBNAILS
        .iter()
        .find_map(|sized| sized(url, edge))
        .or_else(|| enlarged(url, edge))
        .or_else(|| Some(url.to_owned()))
}

/// A square Google cover at `edge` pixels, for one listed smaller than that.
fn enlarged(url: &str, edge: u32) -> Option<String> {
    let (base, options) = url.rsplit_once('=')?;
    if !base.contains(".googleusercontent.com/") {
        return None;
    }
    let (width, rest) = options.strip_prefix('w')?.split_once("-h")?;
    let (height, rest) = rest.split_once('-').unwrap_or((rest, ""));
    if width != height || width.parse::<u32>().ok()? >= edge {
        return None;
    }
    Some(match rest.is_empty() {
        true => format!("{base}=w{edge}-h{edge}"),
        false => format!("{base}=w{edge}-h{edge}-{rest}"),
    })
}

pub fn track(track: &Track) -> Value {
    json!({
        "id": track.id.as_ref().map(ToString::to_string),
        "name": track.name,
        "artists": &*track.artists,
        "artistId": track.artist_refs.iter().find_map(|artist| artist.id.as_ref()),
        "album": &*track.album,
        "albumId": track.album_id,
        "cover": cover(track.cover.as_deref(), SMALL),
        "art": cover(track.cover.as_deref(), LARGE),
        "duration": seconds(track.duration),
        "explicit": track.explicit,
        "playable": track.playable && track.id.is_some(),
    })
}

pub fn album(album: &Album) -> Value {
    json!({
        "kind": "album",
        "id": album.id,
        "name": album.name,
        "subtitle": album.artists,
        "cover": cover(album.cover.as_deref().or(album.cover_large.as_deref()), SMALL),
        "art": cover(album.cover_large.as_deref().or(album.cover.as_deref()), LARGE),
        "year": album.year,
        "release": album.release_type.label(),
    })
}

pub fn playlist(playlist: &Playlist) -> Value {
    json!({
        "kind": "playlist",
        "id": playlist.id,
        "name": playlist.name,
        "subtitle": playlist.owner,
        "cover": cover(playlist.cover.as_deref(), SMALL),
        "art": cover(playlist.cover.as_deref(), LARGE),
        "owned": playlist.owned,
        "editable": playlist.takes_tracks(),
    })
}

pub fn artist(artist: &SavedArtist) -> Value {
    json!({
        "kind": "artist",
        "id": artist.id,
        "name": artist.name,
        "subtitle": "",
        "cover": cover(artist.cover.as_deref(), SMALL),
        "art": cover(artist.cover.as_deref(), LARGE),
    })
}

pub fn genre(genre: &Genre) -> Value {
    json!({
        "kind": "genre",
        "id": genre.id,
        "name": genre.name,
        "subtitle": "",
        "cover": cover(genre.cover.as_deref(), SMALL),
        "art": cover(genre.cover.as_deref(), LARGE),
    })
}

pub fn item(item: &GenreItem) -> Value {
    match item {
        GenreItem::Playlist(it) => playlist(it),
        GenreItem::Album(it) => album(it),
        GenreItem::Genre(it) => genre(it),
        GenreItem::Artist(it) => artist(it),
        GenreItem::Track(it) => json!({
            "kind": "track",
            "id": it.id.as_ref().map(ToString::to_string).unwrap_or_default(),
            "name": it.name,
            "subtitle": &*it.artists,
            "cover": cover(it.cover.as_deref(), SMALL),
            "track": track(it),
        }),
    }
}

pub fn section(title: &str, items: &[GenreItem]) -> Value {
    json!({ "title": title, "items": list(items, item) })
}

pub fn sections(sections: &[GenreSection]) -> Vec<Value> {
    sections
        .iter()
        .filter(|part| !part.items.is_empty())
        .map(|part| section(&part.title, &part.items))
        .collect()
}

pub fn home(feed: &HomeFeed) -> Value {
    let mut all = Vec::new();
    if !feed.listen_again.is_empty() {
        all.push(section("Listen again", &feed.listen_again));
    }
    if let Some(picks) = feed.quick_picks.as_ref().filter(|picks| !picks.is_empty()) {
        let items: Vec<_> = picks.iter().cloned().map(GenreItem::Track).collect();
        all.push(section("Quick picks", &items));
    }
    all.extend(sections(&feed.sections));
    Value::Array(all)
}

pub fn artist_page(artist: &Artist, catalogue: &ArtistCatalogue) -> Value {
    let tracks = match artist.top_tracks.is_empty() {
        true => &catalogue.top_tracks,
        false => &artist.top_tracks,
    };
    let albums = match catalogue.albums.is_empty() {
        true => &artist.albums,
        false => &catalogue.albums,
    };
    json!({
        "name": artist.name,
        "cover": cover(artist.cover_large.as_deref().or(artist.banner.as_deref()), LARGE),
        "biography": artist.biography,
        "listeners": artist.monthly_listeners,
        "followers": artist.followers,
        "tracks": list(tracks, track),
        "albums": list(albums, album),
        "appearsOn": list(&catalogue.appears_on, album),
        "playlists": list(&catalogue.playlists, playlist),
    })
}

pub fn lyrics(hit: &LyricsHit) -> Value {
    let lines = match &hit.lyrics {
        Lyrics::Plain { text, .. } => text
            .lines()
            .map(|line| json!({ "start": null, "text": line, "romanized": null }))
            .collect(),
        Lyrics::Synced { lines } => lines
            .iter()
            .map(|line| {
                json!({
                    "start": seconds(line.start),
                    "text": line.text,
                    "romanized": line.romanized.as_ref().map(|romanized| &romanized.text),
                })
            })
            .collect::<Vec<_>>(),
    };
    json!({
        "source": hit.source,
        "synced": hit.lyrics.synced(),
        "instrumental": hit.instrumental,
        "page": hit.attribution.as_ref().map(|credit| &credit.page),
        "lines": lines,
    })
}

/// What this build can play from the provider, for a service whose desktop playback needs
/// something iOS does not have.
fn caveat(provider: &dyn MusicProvider) -> Option<&'static str> {
    match provider.kind() {
        "apple" => Some("Catalogue songs are protected and can't play here yet."),
        "soundcloud" => Some("Protected label releases can't play here."),
        _ => None,
    }
}

pub fn provider(provider: &dyn MusicProvider) -> Value {
    let methods: Vec<_> = provider
        .sign_in_options()
        .iter()
        .filter_map(|option| match option {
            SignIn::Default => Some("default"),
            SignIn::Anonymous => Some("anonymous"),
            SignIn::Secret => Some("secret"),
            SignIn::Credentials { .. } => Some("credentials"),
            SignIn::Path(_) => None,
        })
        .collect();
    json!({
        "slug": provider.slug(),
        "name": provider.name(),
        "stored": provider.stored(),
        "methods": methods,
        "caveat": caveat(provider),
        "web": provider.web_sign_in().map(|web| json!({
            "url": web.url,
            "domain": web.domain,
            "proof": web.proof,
            "agent": web.agent,
            "style": web.style,
        })),
    })
}

pub fn prompt(prompt: &SignInPrompt) -> Value {
    match prompt {
        SignInPrompt::Accounts(choices) => json!({
            "event": "prompt",
            "kind": "accounts",
            "accounts": choices.accounts.iter().map(|account| json!({
                "id": account.id,
                "name": account.name,
                "detail": account.detail,
            })).collect::<Vec<_>>(),
        }),
        SignInPrompt::Code { code, url } => {
            json!({ "event": "prompt", "kind": "code", "code": code, "url": url })
        }
        SignInPrompt::Url(url) | SignInPrompt::Window(url) => {
            json!({ "event": "prompt", "kind": "url", "url": url })
        }
        SignInPrompt::Secret => json!({ "event": "prompt", "kind": "secret" }),
    }
}
