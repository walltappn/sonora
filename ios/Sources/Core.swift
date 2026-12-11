import Foundation
import Security

struct CoreError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

/// Talks to the Rust core: JSON requests out, answers and events back.
final class Core: @unchecked Sendable {
    static let shared = Core()

    private struct Peek: Decodable {
        let reply: UInt64?
        let event: String?
    }

    private struct Answer<T: Decodable>: Decodable {
        let result: T?
        let error: String?
    }

    /// Takes every event, off the main thread.
    var onEvent: (@Sendable (String, Data) -> Void)?

    private let lock = NSLock()
    private var last: UInt64 = 0
    private var waiting: [UInt64: CheckedContinuation<Data, Never>] = [:]

    static var musicFolder: URL {
        URL.documentsDirectory.appending(path: "Music", directoryHint: .isDirectory)
    }

    func start() {
        let context = Unmanaged.passUnretained(self).toOpaque()
        let master = Keychain.master()
        let callback: sonora_callback = { context, json in
            guard let context else { return }
            let core = Unmanaged<Core>.fromOpaque(context).takeUnretainedValue()
            core.receive(Data(bytes: json, count: strlen(json)))
        }
        Self.musicFolder.path(percentEncoded: false).withCString { music in
            if let master {
                master.withUnsafeBytes { bytes in
                    sonora_start(
                        callback, context, music,
                        bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
                }
            } else {
                sonora_start(callback, context, music, nil, 0)
            }
        }
    }

    private func receive(_ data: Data) {
        guard let peek = try? JSONDecoder().decode(Peek.self, from: data) else { return }
        if let id = peek.reply {
            let continuation = lock.withLock { waiting.removeValue(forKey: id) }
            continuation?.resume(returning: data)
        } else if let event = peek.event {
            onEvent?(event, data)
        }
    }

    private func exchange(_ method: String, _ args: [String: Any]) async throws -> Data {
        let request: [String: Any] = ["method": method, "args": args]
        let body = try JSONSerialization.data(withJSONObject: request)
        let text = String(decoding: body, as: UTF8.self)
        return await withCheckedContinuation { continuation in
            let id = lock.withLock {
                last += 1
                waiting[last] = continuation
                return last
            }
            sonora_call(id, text)
        }
    }

    /// The answer to a request, or nil when it is null.
    func find<T: Decodable>(
        _ method: String, _ args: [String: Any] = [:], as type: T.Type = T.self
    ) async throws -> T? {
        let data = try await exchange(method, args)
        let answer = try JSONDecoder().decode(Answer<T>.self, from: data)
        if let error = answer.error { throw CoreError(message: error) }
        return answer.result
    }

    func call<T: Decodable>(
        _ method: String, _ args: [String: Any] = [:], as type: T.Type = T.self
    ) async throws -> T {
        guard let result: T = try await find(method, args) else {
            throw CoreError(message: "Nothing came back.")
        }
        return result
    }

    /// Sends a request whose answer says nothing beyond whether it worked.
    func run(_ method: String, _ args: [String: Any] = [:]) async throws {
        let _: Ignored? = try await find(method, args)
    }
}

private struct Ignored: Decodable {
    init(from decoder: Decoder) throws {}
}

/// Keeps the key that downloads are sealed with.
private enum Keychain {
    static func master() -> Data? {
        let key: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "sonora.vault",
            kSecAttrAccount as String: "master",
        ]
        var query = key
        query[kSecReturnData as String] = true
        var found: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &found)
        if status == errSecSuccess { return found as? Data }
        // any other failure may pass, and a new key would orphan every download
        guard status == errSecItemNotFound else { return nil }

        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else {
            return nil
        }
        var item = key
        item[kSecValueData as String] = Data(bytes)
        item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else { return nil }
        return Data(bytes)
    }
}
