import SwiftUI
import UIKit

/// What a song's menu can open over the screen.
enum TrackSheet: String, Identifiable {
    case playlists, details, comments

    var id: String { rawValue }

    @MainActor @ViewBuilder func view(_ track: Track) -> some View {
        switch self {
        case .playlists: PlaylistPicker(track: track)
        case .details: SongDetailsView(track: track)
        case .comments: CommentsView(track: track)
        }
    }
}

/// Everything that can be done with a song.
struct TrackMenu: View {
    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    let track: Track
    /// The playlist the song is shown in, when the listener may edit it.
    var playlist: Item?
    @Binding var sheet: TrackSheet?
    let open: @MainActor (Item) -> Void
    var changed: () -> Void = {}

    var body: some View {
        Section {
            Button("Play Next", systemImage: "text.insert") { player.enqueue(track, next: true) }
            Button("Add to Queue", systemImage: "text.append") {
                player.enqueue(track, next: false)
            }
            if session.account?.radio == true && !track.isLocal {
                Button("Song Radio", systemImage: "dot.radiowaves.left.and.right") {
                    player.radio(track)
                }
                if let artist = track.artistItem {
                    Button("\(track.artists) Radio", systemImage: "person.wave.2") {
                        player.radio(of: artist)
                    }
                }
            }
        }
        Section {
            let liked = session.isLiked(track)
            Button(liked ? "Remove Like" : "Like", systemImage: liked ? "heart.slash" : "heart") {
                perform(liked ? "Like removed" : "Liked") { try await session.like(track, !liked) }
            }
            Button("Add to Playlist…", systemImage: "text.badge.plus") { sheet = .playlists }
            downloading
            if let playlist {
                Button("Remove from Playlist", systemImage: "minus.circle", role: .destructive) {
                    perform("Removed") {
                        try await Core.shared.run(
                            "remove_from_playlist", ["id": playlist.id, "track": track.id ?? ""])
                    }
                }
            }
        }
        Section {
            if let album = track.albumItem {
                Button("Go to Album", systemImage: "square.stack") { open(album) }
            }
            if let artist = track.artistItem {
                Button("Go to Artist", systemImage: "music.mic") { open(artist) }
            }
            Button("Song Details", systemImage: "info.circle") { sheet = .details }
            if !track.isLocal {
                if session.account?.comments == true {
                    Button("Comments", systemImage: "bubble.left") { sheet = .comments }
                }
                Button("Share", systemImage: "square.and.arrow.up") {
                    share("track", track.id ?? "", player)
                }
            }
        }
    }

    @ViewBuilder private var downloading: some View {
        if session.isDownloaded(track) {
            Button("Remove Download", systemImage: "trash", role: .destructive) {
                perform("Download removed") {
                    try await Core.shared.run("remove_download", ["id": track.id ?? ""])
                }
            }
        } else if session.account?.downloads == true && !track.isLocal {
            Button("Download", systemImage: "arrow.down.circle") {
                player.notice = "Downloading…"
                perform("Downloaded") {
                    try await Core.shared.run("download", ["id": track.id ?? ""])
                }
            }
        }
    }

    private func perform(_ done: String, _ act: @escaping @MainActor () async throws -> Void) {
        Task {
            do {
                try await act()
                player.notice = done
                changed()
            } catch {
                player.notice = error.localizedDescription
            }
        }
    }
}

/// Opens the system's share sheet with the service's link to something.
@MainActor func share(_ kind: String, _ id: String, _ player: Player) {
    Task {
        do {
            let found = try await Core.shared.find(
                "share", ["kind": kind, "id": id], as: String.self)
            guard let found, let url = URL(string: found) else {
                player.notice = "There is no link to share"
                return
            }
            let scene = UIApplication.shared.connectedScenes
                .compactMap { $0 as? UIWindowScene }
                .first { $0.activationState == .foregroundActive }
            var top = scene?.keyWindow?.rootViewController
            while let next = top?.presentedViewController { top = next }
            top?.present(
                UIActivityViewController(activityItems: [url], applicationActivities: nil),
                animated: true)
        } catch {
            player.notice = error.localizedDescription
        }
    }
}

struct TrackRow: View {
    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    @Environment(\.openItem) private var openItem
    let tracks: [Track]
    let index: Int
    var playlist: Item?
    var changed: () -> Void = {}
    /// Takes the tap in place of playing the list from this song.
    var tapped: ((Track) -> Void)?

    @State private var sheet: TrackSheet?

    private var track: Track { tracks[index] }
    private var isCurrent: Bool { track.id != nil && player.track?.id == track.id }

    var body: some View {
        HStack(spacing: 12) {
            Button {
                if let tapped { tapped(track) } else { player.play(tracks, at: index) }
            } label: {
                label
            }
            .disabled(!track.playable)
            .opacity(track.playable ? 1 : 0.4)
            Menu("More", systemImage: "ellipsis") { menu }
                .labelStyle(.iconOnly)
                .frame(width: 36, height: 44)
                .foregroundStyle(.secondary)
        }
        .buttonStyle(.plain)
        .contextMenu { menu }
        .sheet(item: $sheet) { $0.view(track) }
    }

    private var menu: some View {
        TrackMenu(
            track: track, playlist: playlist, sheet: $sheet, open: openItem, changed: changed)
    }

    private var label: some View {
        HStack(spacing: 12) {
            Cover(address: track.cover, side: 46)
                .overlay {
                    if isCurrent && player.playing {
                        Image(systemName: "waveform")
                            .symbolEffect(.variableColor.iterative)
                            .foregroundStyle(.white)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .background(.black.opacity(0.45), in: .rect(cornerRadius: 8))
                    }
                }
            VStack(alignment: .leading, spacing: 2) {
                Text(track.name)
                    .foregroundStyle(isCurrent ? AnyShapeStyle(.tint) : AnyShapeStyle(.primary))
                HStack(spacing: 4) {
                    if track.explicit { Image(systemName: "e.square.fill") }
                    if session.isDownloaded(track) { Image(systemName: "arrow.down.circle.fill") }
                    if session.isLiked(track) {
                        Image(systemName: "heart.fill").foregroundStyle(.tint)
                    }
                    Text(track.artists)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .contentShape(.rect)
    }
}

/// A list of songs that can be searched and sorted.
struct TrackList: View {
    private enum Order: String, CaseIterable {
        case given = "Default Order"
        case name = "Title"
        case artist = "Artist"
        case album = "Album"
        case length = "Length"
    }

    let tracks: [Track]
    @State private var order = Order.given
    @State private var query = ""

    private var shown: [Track] {
        let found = query.isEmpty
            ? tracks
            : tracks.filter {
                "\($0.name) \($0.artists) \($0.album)".localizedStandardContains(query)
            }
        let by = { (key: (Track) -> String) in
            found.sorted { key($0).localizedStandardCompare(key($1)) == .orderedAscending }
        }
        switch order {
        case .given: return found
        case .name: return by(\.name)
        case .artist: return by(\.artists)
        case .album: return by(\.album)
        case .length: return found.sorted { $0.duration < $1.duration }
        }
    }

    var body: some View {
        let shown = self.shown
        List {
            if !shown.isEmpty {
                PlayButtons(tracks: shown).listRowSeparator(.hidden)
            }
            ForEach(shown.indices, id: \.self) { TrackRow(tracks: shown, index: $0) }
        }
        .listStyle(.plain)
        .searchable(text: $query, prompt: "Find in this list")
        .toolbar {
            Menu("Sort", systemImage: "arrow.up.arrow.down") {
                Picker("Sort", selection: $order) {
                    ForEach(Order.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }
            }
        }
        .overlay {
            if shown.isEmpty && !query.isEmpty { ContentUnavailableView.search(text: query) }
        }
    }
}

struct SongDetailsView: View {
    @Environment(\.dismiss) private var dismiss
    let track: Track

    var body: some View {
        NavigationStack {
            Loaded {
                try await Core.shared.call(
                    "song", ["id": track.id ?? ""], as: SongDetails.self)
            } content: { details in
                List {
                    summary
                    facts(details)
                }
            }
            .navigationTitle("Song Details")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }

    private var summary: some View {
        Section {
            HStack(spacing: 14) {
                Cover(address: track.cover, side: 72)
                VStack(alignment: .leading) {
                    Text(track.name).font(.headline)
                    Text(track.artists).foregroundStyle(.secondary)
                }
            }
            if !track.album.isEmpty { LabeledContent("Album", value: track.album) }
            LabeledContent("Length", value: clock(track.duration))
        }
    }

    @ViewBuilder private func facts(_ details: SongDetails) -> some View {
        Section {
            if let plays = details.plays { LabeledContent("Plays", value: plays.formatted()) }
            if let likes = details.likes { LabeledContent("Likes", value: likes.formatted()) }
            if let label = details.label { LabeledContent("Label", value: label) }
            if let bpm = details.bpm { LabeledContent("BPM", value: "\(Int(bpm))") }
            if !details.genres.isEmpty {
                LabeledContent("Genre", value: details.genres.joined(separator: ", "))
            }
        }
        if !details.credits.isEmpty {
            Section("Credits") {
                ForEach(details.credits.indices, id: \.self) { index in
                    let credit = details.credits[index]
                    VStack(alignment: .leading, spacing: 2) {
                        Text(credit.name)
                        if !credit.role.isEmpty {
                            Text(credit.role).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
        if let description = details.description, !description.isEmpty {
            Section("Description") { Text(description) }
        }
    }
}

struct CommentsView: View {
    @Environment(\.dismiss) private var dismiss
    let track: Track

    var body: some View {
        NavigationStack {
            Loaded {
                try await Core.shared.call(
                    "comments", ["id": track.id ?? ""], as: [Comment].self)
            } content: { comments in
                List(comments.indices, id: \.self) { row(comments[$0]) }
                    .listStyle(.plain)
                    .overlay {
                        if comments.isEmpty {
                            ContentUnavailableView("No comments", systemImage: "bubble.left")
                        }
                    }
            }
            .navigationTitle("Comments")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }

    private func row(_ comment: Comment) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Cover(address: comment.avatar, side: 34, round: true)
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(comment.author).font(.caption.bold())
                    if let at = comment.at {
                        Text(clock(at)).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let likes = comment.likes, likes > 0 {
                        Label(likes.formatted(), systemImage: "hand.thumbsup")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Text(comment.body).font(.callout)
            }
        }
        .padding(.leading, comment.reply ? 28 : 0)
    }
}
