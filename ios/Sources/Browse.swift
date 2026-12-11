import SwiftUI

struct HomeView: View {
    @Environment(Session.self) private var session

    var body: some View {
        Group {
            if let account = session.account {
                Loaded(id: account.slug) {
                    try await Core.shared.call("home", as: [Shelf].self)
                } content: { shelves in
                    Shelves(shelves: shelves)
                }
                .id(account.slug)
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

struct SearchView: View {
    @Environment(Session.self) private var session
    @State private var query = ""
    @State private var results: SearchResults?
    @State private var problem: String?

    var body: some View {
        Group {
            if session.account == nil {
                SignedOutView()
            } else if query.isEmpty {
                GenresView()
            } else {
                list
            }
        }
        .navigationTitle("Search")
        .searchable(text: $query, prompt: "Songs, albums, artists")
        .autocorrectionDisabled()
        .task(id: query) { await search() }
    }

    private var list: some View {
        List {
            if let results {
                if !results.tracks.isEmpty {
                    Section("Songs") {
                        ForEach(results.tracks.indices, id: \.self) {
                            TrackRow(tracks: results.tracks, index: $0)
                        }
                    }
                }
                rows("Artists", results.artists)
                rows("Albums", results.albums)
                rows("Playlists", results.playlists)
            }
        }
        .listStyle(.plain)
        .overlay {
            if let problem {
                ContentUnavailableView(
                    "Search failed", systemImage: "wifi.exclamationmark",
                    description: Text(problem))
            } else if let results {
                if results.isEmpty { ContentUnavailableView.search(text: query) }
            } else {
                ProgressView()
            }
        }
    }

    @ViewBuilder private func rows(_ title: LocalizedStringKey, _ items: [Item]) -> some View {
        if !items.isEmpty {
            Section(title) {
                ForEach(items.indices, id: \.self) { ItemRow(item: items[$0]) }
            }
        }
    }

    private func search() async {
        problem = nil
        guard !query.isEmpty else {
            results = nil
            return
        }
        // waits for a pause in typing
        try? await Task.sleep(for: .milliseconds(350))
        guard !Task.isCancelled else { return }
        do {
            let found = try await Core.shared.call(
                "search", ["query": query], as: SearchResults.self)
            guard !Task.isCancelled else { return }
            results = found
        } catch {
            guard !Task.isCancelled else { return }
            results = nil
            problem = error.localizedDescription
        }
    }
}

struct GenresView: View {
    @Environment(Session.self) private var session

    var body: some View {
        Loaded(id: session.account?.slug) {
            // a service without genres still searches
            (try? await Core.shared.call("genres", as: [Item].self)) ?? []
        } content: { (genres: [Item]) in
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 12) {
                    ForEach(genres.indices, id: \.self) { index in
                        NavigationLink(value: genres[index]) {
                            Text(genres[index].name)
                                .font(.headline)
                                .frame(maxWidth: .infinity, minHeight: 64, alignment: .leading)
                                .padding(.horizontal)
                                .background(.quaternary, in: .rect(cornerRadius: 12))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding()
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

struct SaveButtons: View {
    @Environment(Player.self) private var player
    let item: Item

    var body: some View {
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

/// An album or a playlist.
struct CollectionView: View {
    @Environment(Player.self) private var player
    @Environment(\.dismiss) private var dismiss
    let item: Item

    @State private var tracks: [Track] = []
    @State private var more: String?
    @State private var deleting = false
    @State private var reload = 0

    var body: some View {
        Loaded(id: reload) {
            let page = try await Core.shared.call(
                item.kind, ["id": item.id], as: CollectionPage.self)
            tracks = page.tracks
            more = page.more
            return page
        } content: { page in
            list(page.item)
        }
        .navigationBarTitleDisplayMode(.inline)
        .confirmationDialog(
            "Delete this playlist?", isPresented: $deleting, titleVisibility: .visible
        ) {
            Button("Delete Playlist", role: .destructive) { delete() }
        }
    }

    private func list(_ shown: Item) -> some View {
        List {
            header(shown).listRowSeparator(.hidden)
            ForEach(tracks.indices, id: \.self) { index in
                TrackRow(
                    tracks: tracks, index: index,
                    playlist: shown.editable == true ? shown : nil,
                    changed: { if shown.editable == true { reload += 1 } }
                )
            }
            if let more {
                ProgressView()
                    .frame(maxWidth: .infinity)
                    .task(id: more) { await fetch(more) }
            }
        }
        .listStyle(.plain)
        .toolbar {
            Menu("More", systemImage: "ellipsis.circle") {
                if shown.owned == true && item.kind == "playlist" {
                    Button("Delete Playlist", systemImage: "trash", role: .destructive) {
                        deleting = true
                    }
                } else {
                    SaveButtons(item: item)
                }
            }
        }
    }

    private func header(_ shown: Item) -> some View {
        let year = shown.year.flatMap { $0 > 0 ? String($0) : nil }
        let details = [shown.subtitle, year].compactMap { $0 }.filter { !$0.isEmpty }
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
            Menu("More", systemImage: "ellipsis.circle") { SaveButtons(item: item) }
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
