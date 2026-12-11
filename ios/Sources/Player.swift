import AVFoundation
import MediaPlayer
import SwiftUI

/// What plays and what follows, as the core last reported it, and the lock screen's view of it.
@MainActor @Observable
final class Player {
    private(set) var track: Track?
    private(set) var title: String?
    private(set) var phase = "idle"
    private(set) var duration = 0.0
    private(set) var shuffle = false
    private(set) var repeating = "off"
    private(set) var upcoming: [PlayerSnapshot.Row] = []
    /// A passing message, such as why a song would not play.
    var notice: String?

    private var position = 0.0
    private var reported = Date()
    @ObservationIgnored private var artwork: (address: String, image: MPMediaItemArtwork)?
    @ObservationIgnored private var resumeAfterInterruption = false

    var playing: Bool { phase == "playing" || phase == "loading" }

    /// Where playback is at `date`, carried forward from the core's last report.
    func time(at date: Date) -> Double {
        let ahead = phase == "playing" ? max(0, date.timeIntervalSince(reported)) : 0
        return duration > 0 ? min(position + ahead, duration) : position + ahead
    }

    // MARK: Requests

    func send(_ method: String, _ args: [String: Any] = [:]) {
        Task {
            do { try await Core.shared.run(method, args) } catch {
                notice = error.localizedDescription
            }
        }
    }

    func play(_ tracks: [Track], at index: Int = 0) {
        guard tracks.indices.contains(index) else { return }
        let ids = tracks.compactMap(\.id)
        // songs with no id are left out, which moves the one picked
        let start = tracks[..<index].compactMap(\.id).count
        activate()
        send("play", ["ids": ids, "index": start])
    }

    func shufflePlay(_ tracks: [Track]) {
        guard !tracks.isEmpty else { return }
        activate()
        Task {
            try? await Core.shared.run("shuffle", ["on": true])
            play(tracks, at: Int.random(in: tracks.indices))
        }
    }

    func enqueue(_ track: Track, next: Bool) {
        guard let id = track.id else { return }
        activate()
        send("queue_add", ["ids": [id], "place": next ? "next" : "end"])
        notice = next ? "Playing next" : "Added to queue"
    }

    /// Plays a song and lines up songs like it, rather than whatever it was listed with.
    func playRelated(_ track: Track, searched: Bool = false) {
        guard let id = track.id else { return }
        activate()
        send("play_related", ["id": id, "searched": searched])
    }

    func radio(of item: Item) {
        radio(RadioSeed(kind: item.kind, id: item.id, name: item.name, cover: item.cover))
    }

    func radio(_ track: Track) {
        guard let id = track.id else { return }
        radio(RadioSeed(kind: "track", id: id, name: track.name, cover: track.cover))
    }

    /// Plays songs like the seed for as long as it is left playing, and keeps it on the home page.
    func radio(_ seed: RadioSeed) {
        activate()
        notice = "Starting \(seed.name) Radio…"
        var args: [String: Any] = ["kind": seed.kind, "id": seed.id, "name": seed.name]
        if let cover = seed.cover { args["cover"] = cover }
        send("start_radio", args)
    }

    func station(_ station: Station) {
        activate()
        send("play_station", ["name": station.name, "address": station.address])
    }

    func toggle() { playing ? pause() : resume() }

    func resume() {
        activate()
        send("resume")
    }

    func pause() { send("pause") }
    func next() { send("next") }
    func previous() { send("previous") }

    func seek(_ seconds: Double) {
        position = seconds
        reported = Date()
        send("seek", ["seconds": seconds])
        showOnLockScreen()
    }

    func cycleRepeat() {
        let modes = ["off": "all", "all": "one", "one": "off"]
        send("repeat", ["mode": modes[repeating] ?? "off"])
    }

    // MARK: Events

    func apply(_ snapshot: PlayerSnapshot) {
        track = snapshot.track
        title = snapshot.title
        phase = snapshot.phase
        duration = snapshot.duration
        shuffle = snapshot.shuffle
        repeating = snapshot.repeat
        upcoming = snapshot.upcoming
        place(snapshot.position)
        showOnLockScreen()
    }

    func place(_ seconds: Double) {
        position = seconds
        reported = Date()
    }

    // MARK: System audio

    private func activate() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .default, policy: .longFormAudio)
        try? session.setActive(true)
    }

    /// Takes the lock screen's buttons, and steps aside for calls and pulled headphones.
    func connectToSystem() {
        try? AVAudioSession.sharedInstance()
            .setCategory(.playback, mode: .default, policy: .longFormAudio)

        let commands = MPRemoteCommandCenter.shared()
        let on = { (command: MPRemoteCommand, act: @escaping @MainActor (Player) -> Void) in
            _ = command.addTarget { [weak self] _ in
                Task { @MainActor in if let self { act(self) } }
                return .success
            }
        }
        on(commands.playCommand) { $0.resume() }
        on(commands.pauseCommand) { $0.pause() }
        on(commands.togglePlayPauseCommand) { $0.toggle() }
        on(commands.nextTrackCommand) { $0.next() }
        on(commands.previousTrackCommand) { $0.previous() }
        commands.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let event = event as? MPChangePlaybackPositionCommandEvent else {
                return .commandFailed
            }
            let seconds = event.positionTime
            Task { @MainActor in self?.seek(seconds) }
            return .success
        }

        let center = NotificationCenter.default
        _ = center.addObserver(
            forName: AVAudioSession.interruptionNotification, object: nil, queue: .main
        ) { [weak self] note in
            let info = note.userInfo ?? [:]
            let began = info[AVAudioSessionInterruptionTypeKey] as? UInt
                == AVAudioSession.InterruptionType.began.rawValue
            let options = AVAudioSession.InterruptionOptions(
                rawValue: info[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0)
            let mayResume = options.contains(.shouldResume)
            Task { @MainActor in self?.interrupted(began: began, mayResume: mayResume) }
        }
        _ = center.addObserver(
            forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main
        ) { [weak self] note in
            let reason = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt
            guard reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue else {
                return
            }
            Task { @MainActor in self?.pause() }
        }
    }

    private func interrupted(began: Bool, mayResume: Bool) {
        if began {
            resumeAfterInterruption = playing
            pause()
        } else if mayResume && resumeAfterInterruption {
            resume()
        }
    }

    private func showOnLockScreen() {
        let center = MPNowPlayingInfoCenter.default()
        guard let track else {
            center.nowPlayingInfo = nil
            return
        }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: title ?? track.name,
            MPMediaItemPropertyArtist: title == nil ? track.artists : track.name,
            MPMediaItemPropertyAlbumTitle: track.album,
            MPMediaItemPropertyPlaybackDuration: duration,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: time(at: Date()),
            MPNowPlayingInfoPropertyPlaybackRate: phase == "playing" ? 1.0 : 0.0,
            MPNowPlayingInfoPropertyIsLiveStream: track.isStation,
        ]
        if let address = track.art ?? track.cover {
            if let artwork, artwork.address == address {
                info[MPMediaItemPropertyArtwork] = artwork.image
            } else {
                fetchArtwork(address)
            }
        }
        center.nowPlayingInfo = info
        center.playbackState = playing ? .playing : .paused
    }

    private func fetchArtwork(_ address: String) {
        Task {
            guard let url = coverURL(address),
                let (data, _) = try? await URLSession.shared.data(from: url),
                let image = UIImage(data: data),
                (track?.art ?? track?.cover) == address
            else { return }
            artwork = (address, Self.lockScreenArtwork(image))
            showOnLockScreen()
        }
    }

    /// The system asks for the picture on a queue of its own, so the closure belongs to no actor.
    private nonisolated static func lockScreenArtwork(_ image: UIImage) -> MPMediaItemArtwork {
        MPMediaItemArtwork(boundsSize: image.size) { _ in image }
    }
}

/// A cover's address, which for the listener's own files is a path.
func coverURL(_ address: String?) -> URL? {
    guard let address, !address.isEmpty else { return nil }
    return address.hasPrefix("/") ? URL(fileURLWithPath: address) : URL(string: address)
}
