import AVKit
import SwiftUI

struct NowPlayingView: View {
    private enum Pane { case art, lyrics, queue }

    @Environment(Player.self) private var player
    @Environment(Session.self) private var session
    /// Closes the player and opens a page.
    let open: @MainActor (Item) -> Void
    @State private var pane = Pane.art
    @State private var sheet: TrackSheet?

    var body: some View {
        VStack(spacing: 20) {
            Group {
                switch pane {
                case .art:
                    Cover(address: player.track?.art ?? player.track?.cover)
                        .shadow(radius: 20, y: 8)
                        .scaleEffect(player.playing ? 1 : 0.88)
                        .animation(.spring(duration: 0.4), value: player.playing)
                        .padding(.horizontal, 12)
                case .lyrics: LyricsView()
                case .queue: QueueView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            heading
            if player.track?.isStation == true {
                Label("Live", systemImage: "dot.radiowaves.left.and.right").font(.caption)
            } else {
                Scrubber()
            }
            transport
            bottom
        }
        .padding(24)
        .padding(.top, 8)
        .background { backdrop }
        .sheet(item: $sheet) { sheet in
            if let track = player.track { sheet.view(track) }
        }
    }

    /// The cover, blown up and blurred behind everything.
    private var backdrop: some View {
        ZStack {
            Color(.systemBackground)
            if let url = coverURL(player.track?.cover), !url.isFileURL {
                AsyncImage(url: url) { image in
                    image.resizable().scaledToFill()
                } placeholder: {
                    Color.clear
                }
                .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
                .blur(radius: 60)
                .opacity(0.45)
                .clipped()
            }
        }
        .ignoresSafeArea()
        .accessibilityHidden(true)
    }

    private var heading: some View {
        HStack(spacing: 18) {
            VStack(alignment: .leading, spacing: 4) {
                Text(player.title ?? player.track?.name ?? "Nothing playing").font(.title3.bold())
                if let track = player.track, !track.isStation, let artist = track.artistItem {
                    Button { open(artist) } label: {
                        Text(track.artists)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint("Opens the artist's page")
                } else {
                    Text(player.track?.artists ?? "").foregroundStyle(.secondary)
                }
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            if let track = player.track, !track.isStation {
                let liked = session.isLiked(track)
                Button(liked ? "Remove Like" : "Like", systemImage: liked ? "heart.fill" : "heart") {
                    Task {
                        do { try await session.like(track, !liked) } catch {
                            player.notice = error.localizedDescription
                        }
                    }
                }
                .sensoryFeedback(.impact, trigger: liked)
                Menu("More", systemImage: "ellipsis.circle") {
                    TrackMenu(track: track, sheet: $sheet, open: open)
                }
            }
        }
        .labelStyle(.iconOnly)
        .font(.title2)
    }

    private var transport: some View {
        HStack {
            Button("Shuffle", systemImage: "shuffle") {
                player.send("shuffle", ["on": !player.shuffle])
            }
            .foregroundStyle(player.shuffle ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
            .accessibilityAddTraits(player.shuffle ? .isSelected : [])
            Spacer()
            Button("Previous", systemImage: "backward.fill") { player.previous() }.font(.title)
            Spacer()
            PlayButton(size: 40)
            Spacer()
            Button("Next", systemImage: "forward.fill") { player.next() }.font(.title)
            Spacer()
            Button("Repeat", systemImage: player.repeating == "one" ? "repeat.1" : "repeat") {
                player.cycleRepeat()
            }
            .foregroundStyle(player.repeating == "off" ? AnyShapeStyle(.secondary) : AnyShapeStyle(.tint))
            .accessibilityValue(player.repeating)
        }
        .labelStyle(.iconOnly)
        .foregroundStyle(.primary)
    }

    private var bottom: some View {
        HStack {
            toggle(.lyrics, "Lyrics", "quote.bubble")
            Spacer()
            RoutePicker().frame(width: 36, height: 36)
            Spacer()
            Menu("Sleep Timer", systemImage: "moon.zzz") {
                ForEach([15, 30, 45, 60], id: \.self) { minutes in
                    Button("\(minutes) minutes") { player.send("sleep", ["minutes": minutes]) }
                }
                Button("Off", role: .destructive) { player.send("sleep") }
            }
            Spacer()
            toggle(.queue, "Queue", "list.bullet")
        }
        .labelStyle(.iconOnly)
        .font(.title3)
        .foregroundStyle(.secondary)
    }

    private func toggle(_ target: Pane, _ name: LocalizedStringKey, _ icon: String) -> some View {
        Button(name, systemImage: icon) {
            withAnimation { pane = pane == target ? .art : target }
        }
        .foregroundStyle(pane == target ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
        .accessibilityAddTraits(pane == target ? .isSelected : [])
    }
}

struct Scrubber: View {
    @Environment(Player.self) private var player
    @State private var dragged: Double?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.5)) { context in
            let time = dragged ?? player.time(at: context.date)
            VStack(spacing: 2) {
                Slider(
                    value: Binding(get: { time }, set: { if dragged != nil { dragged = $0 } }),
                    in: 0...max(player.duration, time, 1)
                ) {
                    Text("Position")
                } onEditingChanged: { editing in
                    if editing {
                        dragged = time
                    } else if let target = dragged {
                        player.seek(target)
                        dragged = nil
                    }
                }
                HStack {
                    Text(clock(time))
                    Spacer()
                    Text(clock(player.duration))
                }
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
            }
        }
    }
}

struct RoutePicker: UIViewRepresentable {
    func makeUIView(context: Context) -> AVRoutePickerView {
        let view = AVRoutePickerView()
        view.tintColor = .secondaryLabel
        return view
    }

    func updateUIView(_ view: AVRoutePickerView, context: Context) {}
}

struct LyricsView: View {
    @Environment(Player.self) private var player
    @State private var sheet: LyricsSheet?
    @State private var loading = true

    var body: some View {
        Group {
            if let sheet, !sheet.lines.isEmpty {
                if sheet.synced {
                    TimelineView(.periodic(from: .now, by: 0.25)) { context in
                        LyricsLines(sheet: sheet, current: current(sheet, at: context.date))
                    }
                } else {
                    LyricsLines(sheet: sheet, current: nil)
                }
            } else if loading {
                ProgressView()
            } else {
                ContentUnavailableView(
                    sheet?.instrumental == true ? "Instrumental" : "No lyrics found",
                    systemImage: "quote.bubble")
            }
        }
        .task(id: player.track?.id) {
            sheet = nil
            loading = true
            if let track = player.track, let id = track.id, !track.isStation {
                let found = try? await Core.shared.find("lyrics", ["id": id], as: LyricsSheet.self)
                guard !Task.isCancelled else { return }
                sheet = found
            }
            loading = false
        }
    }

    private func current(_ sheet: LyricsSheet, at date: Date) -> Int? {
        let time = player.time(at: date) + 0.1
        return sheet.lines.lastIndex { ($0.start ?? .infinity) <= time }
    }
}

struct LyricsLines: View {
    @Environment(Player.self) private var player
    let sheet: LyricsSheet
    let current: Int?
    @AppStorage("lyricsSize") private var size = 24.0

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(showsIndicators: false) {
                VStack(alignment: .leading, spacing: 18) {
                    ForEach(sheet.lines.indices, id: \.self) { index in
                        line(index).id(index)
                    }
                    credit
                }
                .padding(.vertical, 40)
            }
            .onChange(of: current, initial: true) { _, index in
                guard let index else { return }
                withAnimation { proxy.scrollTo(index, anchor: .center) }
            }
        }
    }

    private func line(_ index: Int) -> some View {
        let line = sheet.lines[index]
        return VStack(alignment: .leading, spacing: 2) {
            Text(line.text.isEmpty ? "♪" : line.text).font(.system(size: size, weight: .bold))
            if let romanized = line.romanized {
                Text(romanized).font(.subheadline)
            }
        }
        .opacity(!sheet.synced || index == current ? 1 : 0.35)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(.rect)
        .onTapGesture {
            if let start = line.start { player.seek(start) }
        }
    }

    @ViewBuilder private var credit: some View {
        if let page = sheet.page, let url = URL(string: page) {
            Link("Lyrics from \(sheet.source)", destination: url).font(.caption)
        } else {
            Text("Lyrics from \(sheet.source)").font(.caption).foregroundStyle(.secondary)
        }
    }
}

struct QueueView: View {
    @Environment(Player.self) private var player

    var body: some View {
        List {
            Section {
                ForEach(player.upcoming, id: \.uid) { row in
                    Button {
                        player.send("queue_select", ["uid": row.uid])
                    } label: {
                        label(row.track)
                    }
                    .buttonStyle(.plain)
                    .listRowBackground(Color.clear)
                }
                .onMove { from, gap in
                    guard let first = from.first else { return }
                    player.send("queue_move", ["from": first, "gap": gap])
                }
                .onDelete { offsets in
                    for uid in offsets.map({ player.upcoming[$0].uid }) {
                        player.send("queue_remove", ["uid": uid])
                    }
                }
            } header: {
                HStack {
                    Text("Up Next")
                    Spacer()
                    Button("Clear") { player.send("queue_clear") }
                        .font(.caption)
                        .disabled(player.upcoming.isEmpty)
                }
            }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .overlay {
            if player.upcoming.isEmpty {
                ContentUnavailableView("Nothing up next", systemImage: "list.bullet")
            }
        }
    }

    private func label(_ track: Track) -> some View {
        HStack(spacing: 12) {
            Cover(address: track.cover, side: 40)
            VStack(alignment: .leading) {
                Text(track.name)
                Text(track.artists).font(.caption).foregroundStyle(.secondary)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .contentShape(.rect)
    }
}
