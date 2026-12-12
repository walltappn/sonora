import SwiftUI

@main
struct DriftwaveApp: App {
    @State private var player = Player()
    @State private var session = Session()
    @State private var pins = Pins()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(player)
                .environment(session)
                .environment(pins)
                .modifier(LooksModifier())
                .task { await session.begin(player: player) }
        }
    }
}

private struct OpenItemKey: EnvironmentKey {
    static let defaultValue: @MainActor (Item) -> Void = { _ in }
}

extension EnvironmentValues {
    /// Opens an item's page in the current tab, for menus, where links do not navigate.
    var openItem: @MainActor (Item) -> Void {
        get { self[OpenItemKey.self] }
        set { self[OpenItemKey.self] = newValue }
    }
}

struct RootView: View {
    @State private var showingPlayer = false
    @State private var tab = 0
    /// A page the player asked for, which the tab in front opens.
    @State private var wanted: Item?

    var body: some View {
        TabView(selection: $tab) {
            page(0) { HomeView() }.tabItem { Label("Home", systemImage: "house") }
            page(1) { SearchView() }.tabItem { Label("Search", systemImage: "magnifyingglass") }
            page(2) { LibraryView() }.tabItem { Label("Library", systemImage: "books.vertical") }
            page(3) { SettingsView() }.tabItem { Label("Settings", systemImage: "gearshape") }
        }
        .sheet(isPresented: $showingPlayer) {
            NowPlayingView { item in
                showingPlayer = false
                wanted = item
            }
                .modifier(LooksModifier())
                .presentationDragIndicator(.visible)
                .overlay(alignment: .top) { NoticeView() }
        }
        .overlay(alignment: .top) { NoticeView() }
    }

    private func page(_ index: Int, @ViewBuilder _ content: @escaping () -> some View) -> some View {
        TabPage(showingPlayer: $showingPlayer, wanted: $wanted, inFront: tab == index, content: content)
            .tag(index)
    }
}

/// One tab: its own stack of pages, with the mini player below them.
struct TabPage<Content: View>: View {
    @Environment(Player.self) private var player
    @Binding var showingPlayer: Bool
    @Binding var wanted: Item?
    let inFront: Bool
    @ViewBuilder let content: () -> Content

    @State private var path = NavigationPath()

    var body: some View {
        NavigationStack(path: $path) {
            content()
                .modifier(MiniPlayerRoom())
                .navigationDestination(for: Item.self) {
                    ItemPage(item: $0).modifier(MiniPlayerRoom())
                }
                .navigationDestination(for: LibraryList.self) {
                    LibraryListView(list: $0).modifier(MiniPlayerRoom())
                }
        }
        .environment(\.openItem) { path.append($0) }
        .onChange(of: wanted) { _, item in
            guard inFront, let item else { return }
            path.append(item)
            wanted = nil
        }
        // drawn over the pages, which each leave room for it, since a list inside the stack does
        // not always see an inset set on the stack and lets its last rows slip under the player
        .overlay(alignment: .bottom) {
            if player.track != nil {
                MiniPlayer { showingPlayer = true }
            }
        }
    }
}

/// Room at the bottom of a page for the mini player, so nothing ends up under it.
struct MiniPlayerRoom: ViewModifier {
    @Environment(Player.self) private var player

    func body(content: Content) -> some View {
        content.safeAreaInset(edge: .bottom, spacing: 0) {
            if player.track != nil {
                Color.clear.frame(height: MiniPlayer.height)
            }
        }
    }
}

/// A passing message at the top of the screen.
struct NoticeView: View {
    @Environment(Player.self) private var player

    var body: some View {
        if let notice = player.notice {
            Text(notice)
                .font(.subheadline.weight(.medium))
                .padding(.horizontal, 18)
                .padding(.vertical, 12)
                .background(.regularMaterial, in: .capsule)
                .padding()
                .onTapGesture { player.notice = nil }
                .task(id: notice) {
                    try? await Task.sleep(for: .seconds(4))
                    if !Task.isCancelled { player.notice = nil }
                }
        }
    }
}

struct MiniPlayer: View {
    /// The cover, its padding and the gap below.
    static let height: CGFloat = 44 + 8 * 2 + 6

    @Environment(Player.self) private var player
    let open: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Button(action: open) {
                HStack(spacing: 12) {
                    Cover(address: player.track?.cover, side: 44)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(player.title ?? player.track?.name ?? "")
                            .font(.subheadline.weight(.semibold))
                        Text(player.track?.artists ?? "")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens the player")
            PlayButton(size: 24)
            Button("Next", systemImage: "forward.fill") { player.next() }
                .labelStyle(.iconOnly)
        }
        .foregroundStyle(.primary)
        .padding(8)
        .padding(.trailing, 8)
        .background(.regularMaterial, in: .rect(cornerRadius: 14))
        .padding(.horizontal, 10)
        .padding(.bottom, 6)
    }
}

struct PlayButton: View {
    @Environment(Player.self) private var player
    let size: CGFloat

    var body: some View {
        Button {
            player.toggle()
        } label: {
            Group {
                if player.phase == "loading" {
                    ProgressView()
                } else {
                    Image(systemName: player.playing ? "pause.fill" : "play.fill")
                        .font(.system(size: size))
                }
            }
            .frame(width: size * 1.8, height: size * 1.8)
        }
        .accessibilityLabel(player.playing ? "Pause" : "Play")
    }
}
