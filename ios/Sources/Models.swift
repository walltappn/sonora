import Foundation

struct Track: Codable, Hashable {
    var id: String?
    var name: String
    var artists: String
    var artistId: String?
    var album: String
    var albumId: String?
    var cover: String?
    var art: String?
    var duration: Double
    var explicit: Bool
    var playable: Bool

    var isLocal: Bool { id?.hasPrefix("local:") == true }
    var isStation: Bool { id?.hasPrefix("station:") == true }

    var albumItem: Item? {
        albumId.map { Item(kind: "album", id: $0, name: album, subtitle: artists, cover: cover, art: art) }
    }

    var artistItem: Item? {
        artistId.map { Item(kind: "artist", id: $0, name: artists) }
    }
}

/// An album, artist, playlist, genre or single song on a shelf.
struct Item: Codable, Hashable, Identifiable {
    var kind: String
    var id: String
    var name: String
    var subtitle: String?
    var cover: String?
    var art: String?
    var owned: Bool?
    var editable: Bool?
    var year: Int?
    var release: String?
    var track: Track?
    /// What a radio on the home page grows from.
    var seed: RadioSeed?
}

/// A song, artist, album or playlist a radio plays more like.
struct RadioSeed: Codable, Hashable {
    var kind: String
    var id: String
    var name: String
    var cover: String?
}

struct Shelf: Codable, Hashable {
    var title: String
    var items: [Item]
}

struct CollectionPage: Codable {
    var item: Item
    var tracks: [Track]
    var more: String?
}

struct TrackPage: Codable {
    var tracks: [Track]
    var more: String?
}

struct ArtistPage: Codable {
    var name: String
    var cover: String?
    var biography: String?
    var listeners: Int?
    var followers: Int?
    var tracks: [Track]
    var albums: [Item]
    var appearsOn: [Item]
    var playlists: [Item]
}

struct GenrePage: Codable {
    var name: String
    var sections: [Shelf]
}

struct SearchResults: Codable {
    /// The kinds of result, best match first.
    var order: [String] = []
    var tracks: [Track] = []
    var albums: [Item] = []
    var artists: [Item] = []
    var playlists: [Item] = []

    var isEmpty: Bool {
        tracks.isEmpty && albums.isEmpty && artists.isEmpty && playlists.isEmpty
    }
}

struct LyricsSheet: Codable {
    struct Line: Codable {
        var start: Double?
        var text: String
        var romanized: String?
    }

    var source: String
    var synced: Bool
    var instrumental: Bool
    var page: String?
    var lines: [Line]
}

struct Station: Codable, Hashable {
    var name: String
    var address: String
}

struct Provider: Codable, Identifiable, Hashable {
    struct Web: Codable, Hashable {
        var url: String
        var domain: String
        var proof: [String]
        var agent: String?
        var style: String?
    }

    var slug: String
    var name: String
    var stored: Bool
    var methods: [String]
    var caveat: String?
    var web: Web?

    var id: String { slug }
}

struct Account: Codable {
    var slug: String
    var name: String
    var account: String
    var avatar: String?
    var authenticated: Bool
    var radio: Bool
    var downloads: Bool
    var comments: Bool
    var skips: Bool
}

struct Preferences: Codable {
    var quality = "high"
    var normalisation = true
    var gapless = true
    var autoplay = true
    var sponsorblock = false
    var equalizer = false
    var gains = [Double](repeating: 0, count: 10)
}

struct AppState: Codable {
    var session: Account?
    var providers: [Provider]
    var settings: Preferences
}

/// What a running sign-in asks of the listener.
struct Prompt: Codable {
    struct Choice: Codable, Identifiable {
        var id: String
        var name: String
        var detail: String?
    }

    var kind: String
    var url: String?
    var code: String?
    var accounts: [Choice]?

    var link: URL? {
        guard let url else { return nil }
        return URL(string: url.hasPrefix("http") ? url : "https://\(url)")
    }
}

struct PlayerSnapshot: Codable {
    struct Row: Codable {
        var uid: String
        var track: Track
    }

    var phase: String
    var position: Double
    var duration: Double
    var track: Track?
    var title: String?
    var shuffle: Bool
    var `repeat`: String
    var upcoming: [Row]
}

struct SongDetails: Codable {
    struct Credit: Codable {
        var name: String
        var role: String
    }

    var credits: [Credit]
    var description: String?
    var label: String?
    var likes: Int?
    var plays: Int?
    var genres: [String]
    var bpm: Double?
}

struct Comment: Codable {
    var author: String
    var avatar: String?
    var body: String
    var at: Double?
    var likes: Int?
    var reply: Bool
}

struct Scrobbler: Codable, Identifiable {
    var id: String
    var name: String
    var linked: Bool
    var account: String
    var link: String
    var signup: String?
}

func clock(_ seconds: Double) -> String {
    guard seconds.isFinite else { return "0:00" }
    let whole = Int(max(0, seconds))
    let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60)
    return hours > 0
        ? String(format: "%d:%02d:%02d", hours, minutes, rest)
        : String(format: "%d:%02d", minutes, rest)
}
