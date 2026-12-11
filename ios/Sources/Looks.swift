import SwiftUI

/// How the app looks, as the listener chose it.
enum Looks {
    static let accents: [(name: String, color: Color)] = [
        ("Blue", .blue), ("Purple", .purple), ("Pink", .pink), ("Red", .red),
        ("Orange", .orange), ("Yellow", .yellow), ("Green", .green), ("Teal", .teal),
    ]

    static func accent(_ name: String) -> Color {
        accents.first { $0.name == name }?.color ?? .blue
    }

    static func scheme(_ name: String) -> ColorScheme? {
        switch name {
        case "Light": .light
        case "Dark": .dark
        default: nil
        }
    }
}

struct LooksModifier: ViewModifier {
    @AppStorage("accent") private var accent = "Blue"
    @AppStorage("appearance") private var appearance = "System"

    func body(content: Content) -> some View {
        content
            .tint(Looks.accent(accent))
            .preferredColorScheme(Looks.scheme(appearance))
    }
}

struct LooksSettings: View {
    @AppStorage("accent") private var accent = "Blue"
    @AppStorage("appearance") private var appearance = "System"
    @AppStorage("lyricsSize") private var lyricsSize = 24.0

    var body: some View {
        Section("Appearance") {
            Picker("Theme", selection: $appearance) {
                ForEach(["System", "Light", "Dark"], id: \.self) { Text($0).tag($0) }
            }
            Picker("Accent color", selection: $accent) {
                ForEach(Looks.accents, id: \.name) { Text($0.name).tag($0.name) }
            }
            HStack {
                Text("Lyrics size")
                Slider(value: $lyricsSize, in: 16...40, step: 2) { Text("Lyrics size") }
            }
        }
    }
}

/// What the listener pinned to the top of the library.
@MainActor @Observable
final class Pins {
    private static let key = "pins"

    private(set) var items: [Item] = {
        let data = UserDefaults.standard.data(forKey: Pins.key) ?? Data()
        return (try? JSONDecoder().decode([Item].self, from: data)) ?? []
    }()

    func has(_ item: Item) -> Bool { items.contains { $0.kind == item.kind && $0.id == item.id } }

    func toggle(_ item: Item) {
        if has(item) {
            items.removeAll { $0.kind == item.kind && $0.id == item.id }
        } else {
            items.append(item)
        }
        UserDefaults.standard.set(try? JSONEncoder().encode(items), forKey: Self.key)
    }
}

struct ScrobblingView: View {
    @State private var rows: [Scrobbler] = []
    @State private var linking: Scrobbler?
    @State private var first = ""
    @State private var second = ""
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Form {
            Section {
                ForEach(rows) { row in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(row.name)
                            if row.linked {
                                Text(row.account).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        if row.linked {
                            Button("Unlink", role: .destructive) { unlink(row) }
                        } else {
                            Button("Link") {
                                (first, second, problem) = ("", "", nil)
                                linking = row
                            }
                        }
                    }
                    .buttonStyle(.borderless)
                }
            } footer: {
                Text("A song is sent once you have heard half of it, or four minutes.")
            }
        }
        .navigationTitle("Scrobbling")
        .task { rows = (try? await Core.shared.call("scrobblers")) ?? [] }
        .sheet(item: $linking) { form($0) }
    }

    private func form(_ row: Scrobbler) -> some View {
        NavigationStack {
            Form {
                Section {
                    switch row.link {
                    case "server":
                        TextField("Server address", text: $first).keyboardType(.URL)
                        SecureField("API key", text: $second)
                    case "password":
                        TextField("Handle", text: $first)
                        SecureField("App password", text: $second)
                    default:
                        SecureField("User token", text: $second)
                        TextField("Server (optional)", text: $first).keyboardType(.URL)
                    }
                } footer: {
                    if let problem { Text(problem).foregroundStyle(.red) }
                }
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                if let signup = row.signup, let url = URL(string: signup) {
                    Link("Get it from \(row.name)", destination: url)
                }
            }
            .navigationTitle(row.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { linking = nil }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Link") { link(row) }.disabled(second.isEmpty || busy)
                }
            }
        }
    }

    private func link(_ row: Scrobbler) {
        busy = true
        Task {
            do {
                rows = try await Core.shared.call(
                    "link_scrobbler", ["id": row.id, "first": first, "second": second])
                linking = nil
            } catch {
                problem = error.localizedDescription
            }
            busy = false
        }
    }

    private func unlink(_ row: Scrobbler) {
        Task {
            rows = (try? await Core.shared.call("unlink_scrobbler", ["id": row.id])) ?? rows
        }
    }
}
