import SwiftUI

/// Who is signed in, and the sign-in under way.
@MainActor @Observable
final class Session {
    private(set) var state: AppState?
    private(set) var prompt: Prompt?
    private(set) var signingIn = false
    var problem: String?
    /// Goes up whenever the listener's files or downloads change.
    private(set) var library = 0
    private(set) var restoring = true

    /// The ids of the songs the listener likes, and of the ones downloaded.
    private(set) var liked: Set<String> = []
    private(set) var downloaded: Set<String> = []

    var account: Account? { state?.session }

    func isLiked(_ track: Track) -> Bool { track.id.map(liked.contains) ?? false }
    func isDownloaded(_ track: Track) -> Bool { track.id.map(downloaded.contains) ?? false }

    func like(_ track: Track, _ on: Bool) async throws {
        guard let id = track.id else { return }
        try await Core.shared.run("save", ["kind": "track", "id": id, "saved": on])
        if on { liked.insert(id) } else { liked.remove(id) }
    }

    private func readDownloads() async {
        let tracks = (try? await Core.shared.call("downloads", as: [Track].self)) ?? []
        downloaded = Set(tracks.compactMap(\.id))
    }

    private func readLikes() async {
        let slug = account?.slug
        let ids = (try? await Core.shared.call("liked_ids", as: [String].self)) ?? []
        // another service may have been chosen while these came
        if account?.slug == slug { liked = Set(ids) }
    }

    func begin(player: Player) async {
        Core.shared.onEvent = { [weak self, weak player] event, data in
            Task { @MainActor in self?.heard(event, data, player) }
        }
        Core.shared.start()
        player.connectToSystem()
        do {
            state = try await Core.shared.call("restore")
        } catch {
            player.notice = error.localizedDescription
            await refresh()
        }
        restoring = false
        await readDownloads()
        await readLikes()
    }

    func refresh() async {
        if let fresh: AppState = try? await Core.shared.call("state") { state = fresh }
    }

    func set(_ key: String, _ value: Any) {
        Task { try? await Core.shared.run("set", ["key": key, "value": value]) }
    }

    func change(_ edit: (inout Preferences) -> Void) {
        guard var settings = state?.settings else { return }
        edit(&settings)
        state?.settings = settings
    }

    // MARK: Signing in

    func signIn(_ provider: Provider, _ method: String, _ fields: [String: Any] = [:]) {
        prompt = nil
        problem = nil
        signingIn = true
        var args = fields
        args["slug"] = provider.slug
        args["method"] = method
        Task {
            do { try await Core.shared.run("sign_in", args) } catch {
                problem = error.localizedDescription
                signingIn = false
            }
        }
    }

    func answer(_ text: String) {
        prompt = nil
        Task { try? await Core.shared.run("sign_in_input", ["text": text]) }
    }

    func cancelSignIn() {
        guard signingIn else { return }
        signingIn = false
        prompt = nil
        Task { try? await Core.shared.run("cancel_sign_in") }
    }

    func choose(_ provider: Provider) async {
        do {
            state = try await Core.shared.call("switch", ["slug": provider.slug])
            Task { await readLikes() }
        } catch {
            problem = error.localizedDescription
        }
    }

    func signOut(_ slug: String) async {
        if let fresh: AppState = try? await Core.shared.call("sign_out", ["slug": slug]) {
            state = fresh
        }
    }

    private func heard(_ event: String, _ data: Data, _ player: Player?) {
        struct Position: Decodable { let position: Double }
        struct Message: Decodable { let text: String?; let message: String? }
        let decoder = JSONDecoder()
        switch event {
        case "player":
            if let snapshot = try? decoder.decode(PlayerSnapshot.self, from: data) {
                player?.apply(snapshot)
            }
        case "position":
            if let report = try? decoder.decode(Position.self, from: data) {
                player?.place(report.position)
            }
        case "notice":
            player?.notice = (try? decoder.decode(Message.self, from: data))?.text
        case "library":
            library += 1
            Task { await readDownloads() }
        case "prompt":
            if signingIn { prompt = try? decoder.decode(Prompt.self, from: data) }
        case "signed_in":
            prompt = nil
            Task {
                await refresh()
                signingIn = false
                await readLikes()
            }
        case "sign_in_failed":
            prompt = nil
            signingIn = false
            problem = (try? decoder.decode(Message.self, from: data))?.message
        default:
            break
        }
    }
}
