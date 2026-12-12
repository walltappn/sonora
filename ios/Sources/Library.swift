import SwiftUI
import UniformTypeIdentifiers

struct LibraryView: View {
    @Environment(Session.self) private var session
    @Environment(Player.self) private var player
    @Environment(Pins.self) private var pins
    @State private var importing = false

    var body: some View {
        List {
            if !pins.items.isEmpty {
                Section("Pinned") {
                    ForEach(pins.items, id: \.self) { item in
                        ItemRow(item: item)
                            .swipeActions {
                                Button("Unpin") { pins.toggle(item) }
                            }
                    }
                }
            }
            if let account = session.account {
                if account.authenticated {
                    Section(account.name) {
                        row("Playlists", "music.note.list", "playlists")
                        row("Songs", "heart", "tracks")
                        row("Albums", "square.stack", "albums")
                        row("Artists", "music.mic", "artists")
                        row("Recently Played", "clock", "recent")
                    }
                } else {
                    Section {
                        row("Liked Songs", "heart", "tracks")
                        row("Recently Played", "clock", "recent")
                    } header: {
                        Text(account.name)
                    } footer: {
                        Text("You're listening as a guest, so likes stay on this iPhone. Sign in to see your playlists, albums and artists, or pin anything to keep it here.")
                    }
                }
            }
            Section("On This iPhone") {
                NavigationLink(value: LibraryList(title: "Downloads", kind: "downloads", local: false)) {
                    Label("Downloads", systemImage: "arrow.down.circle")
                }
                row("History", "clock.arrow.circlepath", "history", local: true)
                row("Most Played", "chart.bar", "top", local: true)
                row("Songs", "music.note", "tracks", local: true)
                row("Albums", "square.stack", "albums", local: true)
                row("Artists", "music.mic", "artists", local: true)
                row("Playlists", "music.note.list", "playlists", local: true)
                row("Liked", "heart", "liked", local: true)
                Button("Import Music…", systemImage: "square.and.arrow.down") { importing = true }
            }
            Section("Radio") {
                NavigationLink {
                    StationsView().modifier(MiniPlayerRoom())
                } label: {
                    Label("Stations", systemImage: "radio")
                }
            }
        }
        .navigationTitle("Library")
        .fileImporter(
            isPresented: $importing, allowedContentTypes: [.audio], allowsMultipleSelection: true
        ) { result in
            do { copy(try result.get()) } catch { player.notice = error.localizedDescription }
        }
    }

    private func row(
        _ title: String, _ icon: String, _ kind: String, local: Bool = false
    ) -> some View {
        NavigationLink(value: LibraryList(title: title, kind: kind, local: local)) {
            Label(title, systemImage: icon)
        }
    }

    private func copy(_ files: [URL]) {
        Task {
            let copied = await Task.detached { Self.copyIn(files) }.value
            player.notice = copied == files.count
                ? "Imported \(copied) songs" : "Imported \(copied) of \(files.count) songs"
            try? await Core.shared.run("scan")
        }
    }

    private nonisolated static func copyIn(_ files: [URL]) -> Int {
        let manager = FileManager.default
        try? manager.createDirectory(at: Core.musicFolder, withIntermediateDirectories: true)
        return files.filter { file in
            let scoped = file.startAccessingSecurityScopedResource()
            defer { if scoped { file.stopAccessingSecurityScopedResource() } }
            var target = Core.musicFolder.appending(path: file.lastPathComponent)
            if manager.fileExists(atPath: target.path(percentEncoded: false)) {
                // another song may share the name, so neither is lost
                let name = file.deletingPathExtension().lastPathComponent
                target = Core.musicFolder.appending(
                    path: "\(name) \(UUID().uuidString.prefix(4)).\(file.pathExtension)")
            }
            return (try? manager.copyItem(at: file, to: target)) != nil
        }.count
    }
}

/// Names one list of the library, to navigate to.
struct LibraryList: Hashable {
    let title: String
    let kind: String
    let local: Bool
}

struct LibraryListView: View {
    @Environment(Session.self) private var session
    let list: LibraryList

    /// Bumped to load the list again, when it is opened again or pulled down.
    @State private var reloads = 0
    @State private var appeared = false

    private var kind: String { list.kind }
    private var local: Bool { list.local }
    private var ofTracks: Bool { ["tracks", "liked", "recent", "downloads", "history", "top"].contains(kind) }

    var body: some View {
        Group {
            if ofTracks {
                Loaded(id: "\(session.library)-\(reloads)") {
                    if ["downloads", "history", "top"].contains(kind) {
                        return try await Core.shared.call(kind, as: [Track].self)
                    }
                    return try await Core.shared.call(
                        "library", ["kind": kind, "local": local], as: [Track].self)
                } content: { tracks in
                    TrackList(tracks: tracks)
                        .overlay { if tracks.isEmpty { empty } }
                        .refreshable { reloads += 1 }
                }
            } else {
                Loaded(id: session.library) {
                    try await Core.shared.call(
                        "library", ["kind": kind, "local": local], as: [Item].self)
                } content: { items in
                    ItemList(items: items)
                        .overlay { if items.isEmpty { empty } }
                }
            }
        }
        .navigationTitle(list.title)
        // what was heard changes under a list of songs while it is away
        .onAppear {
            if ofTracks && appeared { reloads += 1 }
            appeared = true
        }
    }

    private var empty: some View {
        ContentUnavailableView(
            "Nothing here yet", systemImage: "music.note",
            description: local && !["history", "top"].contains(kind) ? Text("Import music from the Library tab, or copy files to Driftwave › Music in the Files app.") : nil)
    }
}

/// A list of albums, artists or playlists that can be searched and sorted.
struct ItemList: View {
    let items: [Item]
    @State private var query = ""
    @AppStorage("itemsByName") private var byName = false

    private var shown: [Item] {
        let found = query.isEmpty
            ? items
            : items.filter {
                "\($0.name) \($0.subtitle ?? "")".localizedStandardContains(query)
            }
        guard byName else { return found }
        return found.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    var body: some View {
        let shown = self.shown
        List(shown.indices, id: \.self) { ItemRow(item: shown[$0]) }
            .listStyle(.plain)
            .searchable(text: $query, prompt: "Find in this list")
            .toolbar {
                Toggle("Sort by Name", systemImage: "textformat", isOn: $byName)
            }
    }
}

struct StationsView: View {
    @Environment(Player.self) private var player
    @State private var stations: [Station] = []
    @State private var adding = false
    @State private var name = ""
    @State private var address = ""

    var body: some View {
        List {
            ForEach(stations, id: \.self) { station in
                Button(station.name) { player.station(station) }
            }
            .onDelete { offsets in
                let gone = offsets.map { stations[$0].address }
                stations.remove(atOffsets: offsets)
                for address in gone { player.send("remove_station", ["address": address]) }
            }
        }
        .navigationTitle("Stations")
        .toolbar { Button("Add Station", systemImage: "plus") { adding = true } }
        .overlay {
            if stations.isEmpty {
                ContentUnavailableView(
                    "No stations", systemImage: "radio",
                    description: Text("Add the stream address of an internet radio station."))
            }
        }
        .alert("Add Station", isPresented: $adding) {
            TextField("Name", text: $name)
            TextField("Stream address", text: $address)
                .textInputAutocapitalization(.never)
                .keyboardType(.URL)
            Button("Add") { add() }
            Button("Cancel", role: .cancel) {}
        }
        .task { await load() }
    }

    private func load() async {
        stations = (try? await Core.shared.call("stations")) ?? []
    }

    private func add() {
        guard !address.isEmpty else { return }
        let args = ["name": name.isEmpty ? address : name, "address": address]
        (name, address) = ("", "")
        Task {
            try? await Core.shared.run("add_station", args)
            await load()
        }
    }
}
