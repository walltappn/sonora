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
        Image(systemName: round ? "person.fill" : "music.note").foregroundStyle(.secondary)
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
        if let seed = item.seed {
            Button {
                player.radio(seed)
            } label: {
                card.overlay(alignment: .topTrailing) {
                    Image(systemName: "dot.radiowaves.left.and.right")
                        .font(.caption.weight(.bold))
                        .padding(6)
                        .background(.ultraThinMaterial, in: Circle())
                        .padding(6)
                }
            }
            .buttonStyle(.plain)
        } else if let track = item.track {
            Button {
                player.playRelated(track)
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
            if let details = item.cardDetails {
                Text(details).font(.caption).foregroundStyle(.secondary)
            }
        }
        .lineLimit(1)
        .frame(width: 150, alignment: item.kind == "artist" ? .center : .leading)
        // the whole card takes the tap, gaps included
        .contentShape(.rect)
    }
}

extension Item {
    /// Whether an album is a single, an EP or a whole album, when the service says.
    var releaseLabel: String? {
        guard kind == "album", let release = self.release, !release.isEmpty else { return nil }
        return release
    }

    /// The line under a card: the kind of release and its year, or else who made it.
    var cardDetails: String? {
        let year = self.year.flatMap { $0 > 0 ? String($0) : nil }
        let parts = [releaseLabel, year ?? subtitle].compactMap { $0 }.filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// The line under a row: the kind of release and who made it.
    var rowDetails: String? {
        let parts = [releaseLabel, subtitle].compactMap { $0 }.filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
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
                    if let details = item.rowDetails {
                        Text(details).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .lineLimit(1)
                Spacer(minLength: 0)
            }
            // the whole row takes the tap, from the picture to the arrow
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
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
