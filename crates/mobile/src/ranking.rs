//! What comes first when a search finds songs, artists, albums and playlists at once.

use std::cmp::Reverse;
use std::collections::HashSet;

use music::{Album, SavedArtist, Track};

/// How many artists read off the songs join the ones the service found.
const READ_OFF: usize = 5;

/// How well a name answers what was typed, from nothing in common up to the very same words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    #[default]
    None,
    /// Every word typed is somewhere in it.
    Words,
    /// It begins with what was typed.
    Start,
    Whole,
}

/// The words of `text` in lower case, without accents, punctuation or a leading "the".
fn words(text: &str) -> Vec<String> {
    let lower = deunicode::deunicode(text).to_lowercase();
    let mut words: Vec<_> = lower
        .split(|letter: char| !letter.is_alphanumeric() && letter != '\'')
        .map(|word| word.replace('\'', ""))
        .filter(|word| !word.is_empty())
        .collect();
    if words.len() > 1 && words[0] == "the" {
        words.remove(0);
    }
    words
}

pub fn matches(name: &str, query: &str) -> Match {
    let (name, query) = (words(name), words(query));
    if query.is_empty() || name.is_empty() {
        return Match::None;
    }
    if name == query {
        return Match::Whole;
    }
    if name.join(" ").starts_with(&query.join(" ")) {
        return Match::Start;
    }
    let found = |word: &String| name.iter().any(|it| it.starts_with(word.as_str()));
    match query.iter().all(found) {
        true => Match::Words,
        false => Match::None,
    }
}

/// The artists for `query`, best match first: the ones the service found, then any behind the
/// songs that match and that it left out.
pub fn artists(found: Vec<SavedArtist>, tracks: &[Track], query: &str) -> Vec<SavedArtist> {
    let mut seen: HashSet<_> = found.iter().map(|artist| artist.id.clone()).collect();
    let mut names: HashSet<_> = found.iter().map(|artist| words(&artist.name)).collect();
    let behind = tracks
        .iter()
        .flat_map(|track| track.artist_refs.iter())
        .filter(|artist| !artist.channel && matches(&artist.name, query) != Match::None)
        .filter_map(|artist| {
            let id = artist.id.clone()?;
            (seen.insert(id.clone()) && names.insert(words(&artist.name))).then(|| SavedArtist {
                id,
                name: artist.name.clone(),
                ..SavedArtist::default()
            })
        })
        .take(READ_OFF)
        .collect::<Vec<_>>();
    let mut all = found;
    all.extend(behind);
    // a stable sort, so the service's own order stands among equals
    all.sort_by_key(|artist| Reverse(matches(&artist.name, query)));
    all
}

/// How well a song answers what was typed, which may name its artist too.
fn song_matches(track: &Track, query: &str) -> Match {
    let (title, credit) = (words(&track.name), words(&track.artists));
    let typed = words(query);
    let known = |word: &String| title.contains(word) || credit.contains(word);
    let named = !typed.is_empty() && title.iter().all(|word| typed.contains(word));
    let both = match typed.iter().all(known) {
        true if named => Match::Whole,
        true => Match::Words,
        false => Match::None,
    };
    both.max(matches(&track.name, query))
}

/// The kinds of result in the order to show them, by the best match each of them has.
pub fn order(
    query: &str,
    tracks: &[Track],
    artists: &[SavedArtist],
    albums: &[Album],
) -> Vec<&'static str> {
    const LOOKED_AT: usize = 10;
    let song = tracks.iter().take(LOOKED_AT);
    let song = song.map(|it| song_matches(it, query)).max();
    let artist = artists.iter().map(|it| matches(&it.name, query)).max();
    let album = albums.iter().take(LOOKED_AT);
    let album = album.map(|it| matches(&it.name, query)).max();
    // a name shared by an artist and a song most often means the artist
    if artist >= song && artist >= Some(Match::Start) {
        return vec!["artists", "tracks", "albums", "playlists"];
    }
    match (album > song, artist > song) {
        (true, _) => vec!["albums", "tracks", "artists", "playlists"],
        (false, true) => vec!["artists", "tracks", "albums", "playlists"],
        (false, false) => vec!["tracks", "artists", "albums", "playlists"],
    }
}

#[cfg(test)]
mod tests {
    use music::ItemId;

    use super::*;

    fn named(name: &str) -> SavedArtist {
        SavedArtist {
            id: ItemId::read(name),
            name: name.to_owned(),
            ..SavedArtist::default()
        }
    }

    /// The first kind shown for one song, as `title` by `by`, and one artist.
    fn first(query: &str, title: &str, by: &str, artist: &str) -> &'static str {
        let track = Track {
            name: title.to_owned(),
            artists: by.into(),
            ..Track::default()
        };
        order(query, &[track], &[named(artist)], &[])[0]
    }

    #[test]
    fn an_artists_name_puts_artists_first() {
        let (title, by) = ("Around the World", "Daft Punk");
        assert_eq!(first("daft punk", title, by, by), "artists");
        assert_eq!(first("daft", title, by, by), "artists");
        assert_eq!(
            first("Beatles", "Help!", "The Beatles", "The Beatles"),
            "artists"
        );
        assert_eq!(first("weezer", "Weezer", "Weezer", "Weezer"), "artists");
        assert_eq!(first("beyonce", "Halo", "Beyoncé", "Beyoncé"), "artists");
    }

    #[test]
    fn a_songs_name_puts_songs_first() {
        let (title, by) = ("Around the World", "Daft Punk");
        assert_eq!(first("around the world", title, by, by), "tracks");
        assert_eq!(first("daft punk around the world", title, by, by), "tracks");
        assert_eq!(first("hello", "Hello", "Adele", "Hello Kitty"), "tracks");
        assert_eq!(
            first("something else", "Other", "Nobody", "Nobody"),
            "tracks"
        );
    }

    #[test]
    fn the_closest_artist_comes_first() {
        let found = artists(vec![named("Drake Bell"), named("Drake")], &[], "drake");
        assert_eq!(found[0].name, "Drake");
    }
}
