import SwiftUI

struct Cover: View {
    let address: String?
    /// Nil fills the width it is given.
    var side: CGFloat?
    var round = false

    var body: some View {
        Color.secondary.opacity(0.15)
            .aspectRatio(1, contentMode: .fit)
            .overlay { picture }
            .frame(width: side, height: side)
            .clipShape(.rect(cornerRadius: round ? 1000 : 8))
            .accessibilityHidden(true)
    }

    @ViewBuilder private var picture: some View {
        if let url = coverURL(address) {
            if url.isFileURL {
                if let image = UIImage(contentsOfFile: url.path) {
                    Image(uiImage: image).resizable().scaledToFill()
                } else {
                    blank
                }
            } else {
                AsyncImage(url: url) { image in
                    image.resizable().scaledToFill()
                } placeholder: {
                    blank
                }
            }
        } else {
            blank
        }
    }

    private var blank: some View {
        Image(systemName: "music.note").foregroundStyle(.secondary)
    }
}

/// Loads something and shows it, or why it could not, with a way to try again.
struct Loaded<Value, Content: View>: View {
    private struct Key: Hashable {
        let id: AnyHashable
        let attempt: Int
    }

    private let id: AnyHashable
    private let load: @MainActor () async throws -> Value
    private let content: (Value) -> Content

    @State private var value: Value?
    @State private var problem: String?
    @State private var attempt = 0

    /// Loads again whenever `id` changes.
    init(
        id: AnyHashable = 0, load: @escaping @MainActor () async throws -> Value,
        @ViewBuilder content: @escaping (Value) -> Content
    ) {
        self.id = id
        self.load = load
        self.content = content
    }

    var body: some View {
        Group {
            if let value {
                content(value)
            } else if let problem {
                ContentUnavailableView {
                    Label("Couldn't load this", systemImage: "wifi.exclamationmark")
                } description: {
                    Text(problem)
                } actions: {
                    Button("Try Again") { attempt += 1 }
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: Key(id: id, attempt: attempt)) { await fetch() }
        .refreshable { await fetch() }
    }

    private func fetch() async {
        do {
            let fresh = try await load()
            guard !Task.isCancelled else { return }
            value = fresh
            problem = nil
        } catch {
            guard !Task.isCancelled else { return }
            problem = error.localizedDescription
        }
    }
}

struct TrackRow: View {
    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    @Environment(\.openItem) private var openItem
    let tracks: [Track]
    let index: Int
    /// The playlist the row belongs to, when the listener may edit it.
    var playlist: Item?
    var downloaded = false
    var changed: () -> Void = {}

    @State private var picking = false

    private var track: Track { tracks[index] }
    private var isCurrent: Bool { track.id != nil && player.track?.id == track.id }

    var body: some View {
        HStack(spacing: 12) {
            Button {
                player.play(tracks, at: index)
            } label: {
                label
            }
            .disabled(!track.playable)
            .opacity(track.playable ? 1 : 0.4)
            Menu("More", systemImage: "ellipsis") { actions }
                .labelStyle(.iconOnly)
                .frame(width: 36, height: 44)
                .foregroundStyle(.secondary)
        }
        .buttonStyle(.plain)
        .contextMenu { actions }
        .sheet(isPresented: $picking) { PlaylistPicker(track: track) }
    }

    private var label: some View {
        HStack(spacing: 12) {
            Cover(address: track.cover, side: 46)
            VStack(alignment: .leading, spacing: 2) {
                Text(track.name)
                    .foregroundStyle(isCurrent ? Color.accentColor : Color.primary)
                HStack(spacing: 4) {
                    if track.explicit { Image(systemName: "e.square.fill") }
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

    @ViewBuilder private var actions: some View {
        Section {
            Button("Play Next", systemImage: "text.insert") { player.enqueue(track, next: true) }
            Button("Add to Queue", systemImage: "text.append") {
                player.enqueue(track, next: false)
            }
            if session.account?.radio == true && !track.isLocal {
                Button("Start Radio", systemImage: "dot.radiowaves.left.and.right") {
                    player.radio(track)
                }
            }
        }
        Section {
            Button("Like", systemImage: "heart") { save(true) }
            Button("Remove Like", systemImage: "heart.slash") { save(false) }
            Button("Add to Playlist…", systemImage: "text.badge.plus") { picking = true }
            downloading
            if let playlist {
                Button("Remove from Playlist", systemImage: "minus.circle", role: .destructive) {
                    perform(
                        "remove_from_playlist", ["id": playlist.id, "track": track.id ?? ""],
                        done: "Removed")
                }
            }
        }
        Section {
            if let album = track.albumItem {
                Button("Go to Album", systemImage: "square.stack") { openItem(album) }
            }
            if let artist = track.artistItem {
                Button("Go to Artist", systemImage: "music.mic") { openItem(artist) }
            }
        }
    }

    @ViewBuilder private var downloading: some View {
        if downloaded {
            Button("Remove Download", systemImage: "trash", role: .destructive) {
                perform("remove_download", ["id": track.id ?? ""], done: "Download removed")
            }
        } else if session.account?.downloads == true && !track.isLocal {
            Button("Download", systemImage: "arrow.down.circle") {
                player.notice = "Downloading…"
                perform("download", ["id": track.id ?? ""], done: "Downloaded")
            }
        }
    }

    private func save(_ saved: Bool) {
        perform(
            "save", ["kind": "track", "id": track.id ?? "", "saved": saved],
            done: saved ? "Liked" : "Like removed")
    }

    private func perform(_ method: String, _ args: [String: Any], done: String) {
        Task {
            do {
                try await Core.shared.run(method, args)
                player.notice = done
                changed()
            } catch {
                player.notice = error.localizedDescription
            }
        }
    }
}

/// Picks a playlist for a song, or makes a new one for it.
struct PlaylistPicker: View {
    @Environment(Player.self) private var player
    @Environment(\.dismiss) private var dismiss
    let track: Track

    @State private var naming = false
    @State private var name = ""

    var body: some View {
        NavigationStack {
            Loaded {
                try await Core.shared.call(
                    "library", ["kind": "playlists", "local": track.isLocal], as: [Item].self)
            } content: { playlists in
                List {
                    Button("New Playlist…", systemImage: "plus") { naming = true }
                    ForEach(playlists.filter { $0.editable == true }) { playlist in
                        Button(playlist.name) { Task { await add(to: playlist.id) } }
                    }
                }
            }
            .navigationTitle("Add to Playlist")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Cancel") { dismiss() } }
            .alert("New Playlist", isPresented: $naming) {
                TextField("Name", text: $name)
                Button("Create") { Task { await create() } }
                Button("Cancel", role: .cancel) {}
            }
        }
    }

    private func create() async {
        guard !name.isEmpty else { return }
        do {
            let id = try await Core.shared.call(
                "create_playlist", ["name": name, "local": track.isLocal], as: String.self)
            await add(to: id)
        } catch {
            player.notice = error.localizedDescription
            dismiss()
        }
    }

    private func add(to id: String) async {
        do {
            try await Core.shared.run("add_to_playlist", ["id": id, "track": track.id ?? ""])
            player.notice = "Added to playlist"
        } catch {
            player.notice = error.localizedDescription
        }
        dismiss()
    }
}

/// One thing on a shelf: a song plays, anything else opens.
struct ItemCard: View {
    @Environment(Player.self) private var player
    let item: Item

    var body: some View {
        if let track = item.track {
            Button {
                player.play([track])
            } label: {
                card
            }
            .buttonStyle(.plain)
        } else {
            NavigationLink(value: item) { card }.buttonStyle(.plain)
        }
    }

    private var card: some View {
        VStack(alignment: item.kind == "artist" ? .center : .leading, spacing: 4) {
            Cover(address: item.cover, side: 150, round: item.kind == "artist")
                .padding(.bottom, 2)
            Text(item.name).font(.subheadline.weight(.medium))
            if let subtitle = item.subtitle, !subtitle.isEmpty {
                Text(subtitle).font(.caption).foregroundStyle(.secondary)
            }
        }
        .lineLimit(1)
        .frame(width: 150)
    }
}

struct ItemShelf: View {
    let title: String
    let items: [Item]

    var body: some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                Text(title).font(.title3.bold()).padding(.horizontal)
                ScrollView(.horizontal, showsIndicators: false) {
                    LazyHStack(alignment: .top, spacing: 14) {
                        ForEach(items.indices, id: \.self) { ItemCard(item: items[$0]) }
                    }
                    .padding(.horizontal)
                }
            }
        }
    }
}

struct ItemRow: View {
    let item: Item

    var body: some View {
        NavigationLink(value: item) {
            HStack(spacing: 12) {
                Cover(address: item.cover, side: 50, round: item.kind == "artist")
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name)
                    if let subtitle = item.subtitle, !subtitle.isEmpty {
                        Text(subtitle).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .lineLimit(1)
            }
        }
    }
}

/// What a screen shows while no service is signed in.
struct SignedOutView: View {
    @State private var choosing = false

    var body: some View {
        ContentUnavailableView {
            Label("Connect your music", systemImage: "music.note.house")
        } description: {
            Text("Sign in to a streaming service or your own server. YouTube Music works without an account.")
        } actions: {
            Button("Choose a Service") { choosing = true }.buttonStyle(.borderedProminent)
        }
        .sheet(isPresented: $choosing) { ServicesView() }
    }
}
