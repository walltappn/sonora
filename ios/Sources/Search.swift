import SwiftUI

/// The words searched for lately, the last first.
@MainActor @Observable
final class SearchTerms {
    private static let key = "recentSearches"
    private static let limit = 12

    private(set) var all = UserDefaults.standard.stringArray(forKey: SearchTerms.key) ?? []

    func add(_ term: String) {
        let term = term.trimmingCharacters(in: .whitespaces)
        guard !term.isEmpty else { return }
        keep([term] + all.filter { $0.caseInsensitiveCompare(term) != .orderedSame })
    }

    func clear() { keep([]) }

    private func keep(_ terms: [String]) {
        all = Array(terms.prefix(Self.limit))
        UserDefaults.standard.set(all, forKey: Self.key)
    }
}

struct SearchView: View {
    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    @State private var query = ""
    @State private var results: SearchResults?
    @State private var problem: String?
    @State private var terms = SearchTerms()
    @State private var songs: [Track] = []
    @State private var allSongs = false

    private static let fewSongs = 6

    var body: some View {
        Group {
            if session.account == nil {
                SignedOutView()
            } else if query.isEmpty {
                recents
            } else {
                list
            }
        }
        .navigationTitle("Search")
        .searchable(
            text: $query, placement: .navigationBarDrawer(displayMode: .always),
            prompt: "Songs, albums, artists"
        )
        .autocorrectionDisabled()
        .onSubmit(of: .search) { terms.add(query) }
        .task(id: query) { await search() }
        .task(id: session.account?.slug) { await readSongs() }
        .onAppear { Task { await readSongs() } }
    }

    // MARK: Before anything is typed

    private var recents: some View {
        List {
            if !terms.all.isEmpty || !songs.isEmpty {
                Section {
                    if !terms.all.isEmpty { chips }
                    ForEach(songs.indices, id: \.self) { index in
                        TrackRow(tracks: songs, index: index, tapped: { play($0) })
                            .swipeActions {
                                Button("Remove", role: .destructive) { forget(songs[index]) }
                            }
                    }
                } header: {
                    HStack {
                        Text("Recently Searched")
                        Spacer()
                        Button("Clear") { forget(nil) }.font(.caption)
                    }
                }
            }
            Section("Browse") {
                GenreGrid()
                    .listRowInsets(EdgeInsets())
                    .listRowSeparator(.hidden)
            }
        }
        .listStyle(.plain)
    }

    private var chips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack {
                ForEach(terms.all, id: \.self) { term in
                    Button(term, systemImage: "clock.arrow.circlepath") { query = term }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                        .font(.subheadline)
                }
            }
        }
        .listRowSeparator(.hidden)
    }

    // MARK: Results

    private var list: some View {
        List {
            if let results {
                ForEach(results.order, id: \.self) { kind in
                    switch kind {
                    case "artists": rows("Artists", results.artists)
                    case "albums": rows("Albums", results.albums)
                    case "playlists": rows("Playlists", results.playlists)
                    default: songRows(results.tracks)
                    }
                }
            }
        }
        .listStyle(.plain)
        // a search whose results were left for a page is worth remembering
        .onDisappear {
            if let results, !results.isEmpty { terms.add(query) }
        }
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

    /// The first few songs, so what comes after them is not a long way down.
    @ViewBuilder private func songRows(_ tracks: [Track]) -> some View {
        if !tracks.isEmpty {
            Section("Songs") {
                ForEach(allSongs ? tracks.indices : tracks.indices.prefix(Self.fewSongs), id: \.self) {
                    TrackRow(tracks: tracks, index: $0, tapped: { play($0) })
                }
                if !allSongs && tracks.count > Self.fewSongs {
                    Button("Show All Songs") { withAnimation { allSongs = true } }
                }
            }
        }
    }

    @ViewBuilder private func rows(_ title: LocalizedStringKey, _ items: [Item]) -> some View {
        if !items.isEmpty {
            Section(title) {
                ForEach(items.indices, id: \.self) { index in
                    // no tap gesture on top of the link: it would take taps on the name and
                    // picture away from the link, leaving only the empty part of the row working
                    ItemRow(item: items[index])
                }
            }
        }
    }

    /// Plays a song that was searched for, with songs like it after it.
    private func play(_ track: Track) {
        terms.add(query)
        player.playRelated(track, searched: true)
        guard !query.isEmpty else { return }
        songs.removeAll { $0.id == track.id }
        songs.insert(track, at: 0)
    }

    private func forget(_ track: Track?) {
        if let track {
            songs.removeAll { $0.id == track.id }
            player.send("forget_searched", ["id": track.id ?? ""])
        } else {
            songs = []
            terms.clear()
            player.send("forget_searched")
        }
    }

    private func readSongs() async {
        songs = (try? await Core.shared.call("searched", as: [Track].self)) ?? songs
    }

    private func search() async {
        problem = nil
        allSongs = false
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

struct GenreGrid: View {
    @Environment(Session.self) private var session
    @Environment(\.openItem) private var openItem
    @State private var genres: [Item] = []

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 12) {
            ForEach(genres.indices, id: \.self) { index in
                Button {
                    openItem(genres[index])
                } label: {
                    Text(genres[index].name)
                        .font(.headline)
                        .frame(maxWidth: .infinity, minHeight: 64, alignment: .leading)
                        .padding(.horizontal)
                        .background(.quaternary, in: .rect(cornerRadius: 12))
                        .contentShape(.rect(cornerRadius: 12))
                }
                .buttonStyle(.plain)
            }
        }
        .padding()
        .task(id: session.account?.slug) {
            // a service without genres still searches
            genres = (try? await Core.shared.call("genres", as: [Item].self)) ?? []
        }
    }
}
