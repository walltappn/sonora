import SwiftUI

struct HomeView: View {
    @Environment(Session.self) private var session
    @State private var reloads = 0
    @State private var loaded: Date?

    private func reload() {
        reloads += 1
        loaded = .now
    }

    var body: some View {
        Group {
            if let account = session.account {
                Loaded(id: "\(account.slug)-\(reloads)") {
                    try await Core.shared.call("home_page", as: [Shelf].self)
                } content: { shelves in
                    Shelves(shelves: shelves)
                        .refreshable { reload() }
                }
                .id(account.slug)
                .onAppear {
                    // what was heard meanwhile changes the page, though not every time it is seen
                    if let loaded, Date.now.timeIntervalSince(loaded) > 120 { reload() }
                    if loaded == nil { loaded = .now }
                }
            } else if session.restoring {
                ProgressView()
            } else {
                SignedOutView()
            }
        }
        .navigationTitle("Home")
    }
}

struct Shelves: View {
    let shelves: [Shelf]

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 28) {
                ForEach(shelves.indices, id: \.self) { index in
                    ItemShelf(title: shelves[index].title, items: shelves[index].items)
                }
            }
            .padding(.vertical)
        }
        .overlay {
            if shelves.isEmpty {
                ContentUnavailableView("Nothing here yet", systemImage: "music.note")
            }
        }
    }
}

/// The page of whatever an item names.
struct ItemPage: View {
    let item: Item

    var body: some View {
        switch item.kind {
        case "artist": ArtistView(item: item)
        case "genre": GenreView(item: item)
        default: CollectionView(item: item)
        }
    }
}

struct GenreView: View {
    let item: Item

    var body: some View {
        Loaded {
            try await Core.shared.call("genre", ["id": item.id], as: GenrePage.self)
        } content: { page in
            Shelves(shelves: page.sections)
        }
        .navigationTitle(item.name)
    }
}

/// What can be done with an album, artist or playlist.
struct ItemMenu: View {
    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    @Environment(Pins.self) private var pins
    let item: Item

    var body: some View {
        if session.account?.radio == true {
            Button("Start Radio", systemImage: "dot.radiowaves.left.and.right") {
                player.radio(of: item)
            }
        }
        Button(pins.has(item) ? "Unpin" : "Pin to Library", systemImage: "pin") {
            pins.toggle(item)
        }
        Button("Share", systemImage: "square.and.arrow.up") { share(item.kind, item.id, player) }
        Divider()
        Button("Add to Library", systemImage: "plus") { save(true) }
        Button("Remove from Library", systemImage: "minus") { save(false) }
    }

    private func save(_ saved: Bool) {
        Task {
            do {
                try await Core.shared.run(
                    "save", ["kind": item.kind, "id": item.id, "saved": saved])
                player.notice = saved ? "Added to library" : "Removed from library"
            } catch {
                player.notice = error.localizedDescription
            }
        }
    }
}

/// Which load of an album or playlist a page shows.
private struct Shown: Hashable {
    let id: String
    let reload: Int
    let count: Int
}

/// An album or a playlist.
struct CollectionView: View {
    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    @Environment(\.dismiss) private var dismiss
    let item: Item

    @State private var tracks: [Track] = []
    @State private var more: String?
    @State private var deleting = false
    @State private var reload = 0
    @State private var renaming = false
    @State private var name = ""
    @State private var query = ""
    @State private var related: [Item] = []

    private var found: [Track] {
        guard !query.isEmpty else { return tracks }
        return tracks.filter { "\($0.name) \($0.artists)".localizedStandardContains(query) }
    }

    var body: some View {
        Loaded(id: reload) {
            // the cover this album was shown with, since its own page may name another
            var args: [String: Any] = ["id": item.id]
            if item.kind == "album", let cover = item.art ?? item.cover { args["cover"] = cover }
            return try await Core.shared.call(item.kind, args, as: CollectionPage.self)
        } content: { page in
            list(page.item)
                // kept once the page is on screen: set from inside the load, the songs could be
                // dropped, as a page opened from a link may be made before it is shown
                .task(id: Shown(id: item.id, reload: reload, count: page.tracks.count)) {
                    tracks = page.tracks
                    more = page.more
                }
        }
        .navigationBarTitleDisplayMode(.inline)
        .confirmationDialog(
            "Delete this playlist?", isPresented: $deleting, titleVisibility: .visible
        ) {
            Button("Delete Playlist", role: .destructive) { delete() }
        }
        .alert("Rename Playlist", isPresented: $renaming) {
            TextField("Name", text: $name)
            Button("Rename") { rename() }
            Button("Cancel", role: .cancel) {}
        }
        .searchable(text: $query, prompt: "Find in this list")
        .task {
            guard item.kind == "album" else { return }
            related = (try? await Core.shared.call("album_related", ["id": item.id])) ?? []
        }
    }

    /// The item as the page came to know it, so a pin keeps its name and cover.
    private func pinned(_ shown: Item) -> Item {
        var kept = item
        if !shown.name.isEmpty { kept.name = shown.name }
        kept.subtitle = shown.subtitle ?? kept.subtitle
        kept.cover = shown.cover ?? kept.cover
        kept.art = shown.art ?? kept.art
        return kept
    }

    private func rename() {
        guard !name.isEmpty else { return }
        Task {
            do {
                try await Core.shared.run("rename_playlist", ["id": item.id, "name": name])
                reload += 1
            } catch {
                player.notice = error.localizedDescription
            }
        }
    }

    private func list(_ shown: Item) -> some View {
        let found = self.found
        return List {
            header(shown).listRowSeparator(.hidden)
            ForEach(found.indices, id: \.self) { index in
                TrackRow(
                    tracks: found, index: index,
                    playlist: shown.editable == true ? shown : nil,
                    changed: { if shown.editable == true { reload += 1 } }
                )
            }
            if let more {
                ProgressView()
                    .frame(maxWidth: .infinity)
                    .task(id: more) { await fetch(more) }
            }
            if !related.isEmpty {
                ItemShelf(title: "You Might Also Like", items: related)
                    .listRowInsets(EdgeInsets(top: 12, leading: 0, bottom: 12, trailing: 0))
                    .listRowSeparator(.hidden)
            }
        }
        .listStyle(.plain)
        .toolbar {
            Menu("More", systemImage: "ellipsis.circle") {
                if session.account?.downloads == true {
                    Button("Download All", systemImage: "arrow.down.circle") {
                        player.notice = "Downloading…"
                        player.send("download_all", ["ids": tracks.compactMap(\.id)])
                    }
                }
                ItemMenu(item: pinned(shown))
                if shown.owned == true && item.kind == "playlist" {
                    Button("Rename…", systemImage: "pencil") {
                        name = shown.name
                        renaming = true
                    }
                    Button("Delete Playlist", systemImage: "trash", role: .destructive) {
                        deleting = true
                    }
                }
            }
        }
    }

    private func header(_ shown: Item) -> some View {
        let year = shown.year.flatMap { $0 > 0 ? String($0) : nil }
        let release = shown.releaseLabel ?? item.releaseLabel
        let details = [release, shown.subtitle, year].compactMap { $0 }.filter { !$0.isEmpty }
        return VStack(spacing: 10) {
            Cover(address: shown.art ?? item.art ?? tracks.first?.art, side: 220)
            Text(shown.name.isEmpty ? item.name : shown.name)
                .font(.title2.bold())
                .multilineTextAlignment(.center)
            Text(details.joined(separator: " · "))
                .font(.subheadline)
                .foregroundStyle(.secondary)
            PlayButtons(tracks: tracks)
        }
        .frame(maxWidth: .infinity)
    }

    private func fetch(_ from: String) async {
        do {
            let page = try await Core.shared.call(
                "playlist_more", ["id": item.id, "more": from], as: TrackPage.self)
            guard !Task.isCancelled else { return }
            tracks += page.tracks
            more = page.more
        } catch {
            if !Task.isCancelled { more = nil }
        }
    }

    private func delete() {
        Task {
            do {
                try await Core.shared.run("delete_playlist", ["id": item.id])
                dismiss()
            } catch {
                player.notice = error.localizedDescription
            }
        }
    }
}

struct PlayButtons: View {
    @Environment(Player.self) private var player
    let tracks: [Track]

    var body: some View {
        HStack(spacing: 12) {
            Button {
                player.play(tracks)
            } label: {
                Label("Play", systemImage: "play.fill").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            Button {
                player.shufflePlay(tracks)
            } label: {
                Label("Shuffle", systemImage: "shuffle").frame(maxWidth: .infinity)
            }
            .buttonStyle(.bordered)
        }
        .controlSize(.large)
        .disabled(tracks.isEmpty)
    }
}

struct ArtistView: View {
    let item: Item
    @State private var expanded = false

    var body: some View {
        Loaded {
            try await Core.shared.call("artist", ["id": item.id], as: ArtistPage.self)
        } content: { page in
            List {
                header(page)
                if !page.tracks.isEmpty {
                    Section("Top Songs") {
                        ForEach(page.tracks.indices.prefix(10), id: \.self) {
                            TrackRow(tracks: page.tracks, index: $0)
                        }
                    }
                }
                Group {
                    ItemShelf(title: "Albums and Singles", items: page.albums)
                    ItemShelf(title: "Appears On", items: page.appearsOn)
                    ItemShelf(title: "Playlists", items: page.playlists)
                }
                .listRowInsets(EdgeInsets(top: 12, leading: 0, bottom: 12, trailing: 0))
                .listRowSeparator(.hidden)
                if let biography = page.biography, !biography.isEmpty {
                    Section("About") {
                        Text(biography)
                            .lineLimit(expanded ? nil : 5)
                            .onTapGesture { expanded.toggle() }
                    }
                }
            }
            .listStyle(.plain)
        }
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            Menu("More", systemImage: "ellipsis.circle") { ItemMenu(item: item) }
        }
    }

    private func header(_ page: ArtistPage) -> some View {
        VStack(spacing: 10) {
            Cover(address: page.cover ?? item.art, side: 200, round: true)
            Text(page.name).font(.largeTitle.bold()).multilineTextAlignment(.center)
            if let listeners = page.listeners {
                Text("\(listeners.formatted()) monthly listeners")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            PlayButtons(tracks: page.tracks)
        }
        .frame(maxWidth: .infinity)
        .listRowSeparator(.hidden)
    }
}
