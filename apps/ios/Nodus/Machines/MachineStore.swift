import Foundation
import NodusKit
import Security

/// A machine the phone paired with, as it keeps it between launches
/// (27 MOB-019). Its token isn't here: that's in the Keychain (MOB-018).
struct SavedMachine: Codable, Hashable, Sendable {
    /// `http://<address>:<port>`, which names the machine on this phone.
    var url: String
    var name: String
    var kind: MachineKind
    var pairedAt: Date
    /// When it was last connected.
    var lastSeen: Date?
}

/// What the phone last read from a machine (MOB-102), so a machine it can't
/// reach still opens, read-only (MOB-112): its projects and their counts,
/// what needs you there, the boards it read for their cards, and the newest
/// rows of the chats it opened (MOB-132).
struct Snapshot: Codable, Hashable, Sendable {
    var hello: Hello?
    var projects: [Project]
    var stats: [String: ProjectStats]
    /// Nil in a snapshot from before S10, or from a machine that doesn't
    /// know `needs:list`.
    var needs: [Need]?
    var boards: [String: BoardSnapshot]?
    /// By session; nil in a snapshot from before S11.
    var chats: [String: SavedChat]?
    /// The rails of the boards read, by project; nil in a snapshot from
    /// before S16.
    var rails: [String: [RailGlance]]?
    /// The boards read, as the Board tab draws them, by project; nil in a
    /// snapshot from before S17.
    var scenes: [String: BoardScene]?
    var savedAt: Date
}

/// A chat as the phone last showed it: its newest rows (MOB-132).
struct SavedChat: Codable, Hashable, Sendable {
    var page: ChatPage
    var savedAt: Date
}

/// Where the paired machines are kept: the list in a file of the app's
/// own, each token in the Keychain, and each machine's last snapshot on
/// disk. Nothing secret goes in a file.
struct MachineStore: Sendable {
    /// The app's Application Support folder, or a test's.
    let folder: URL
    /// The Keychain items' service.
    let service: String

    static let app = MachineStore(
        folder: URL.applicationSupportDirectory.appending(path: "Machines", directoryHint: .isDirectory),
        service: "dev.saleem.nodus.ios.machine")

    private var list: URL { folder.appending(path: "machines.json") }
    private var snapshots: URL { folder.appending(path: "Snapshots", directoryHint: .isDirectory) }

    // ---- the list

    /// The paired machines, in the order they paired. A machine whose token
    /// isn't in the Keychain any more (a phone restored from a backup,
    /// MOB-018) is left out, so it pairs again.
    func machines() -> [(SavedMachine, token: String)] {
        guard let data = try? Data(contentsOf: list),
            let saved = try? JSONDecoder.store.decode([SavedMachine].self, from: data)
        else { return [] }
        return saved.compactMap { machine in token(for: machine.url).map { (machine, $0) } }
    }

    func save(_ machines: [SavedMachine]) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        if let data = try? JSONEncoder.store.encode(machines) {
            try? data.write(to: list, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        }
    }

    // ---- tokens (MOB-018)

    /// One generic password per machine, by its URL, readable after the
    /// phone's first unlock, and never in a backup or on another device.
    func keep(token: String, for url: String) {
        let item = query(url)
        let found = SecItemCopyMatching(item as CFDictionary, nil)
        let fields: [String: Any] = [
            kSecValueData as String: Data(token.utf8),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        if found == errSecSuccess {
            SecItemUpdate(item as CFDictionary, fields as CFDictionary)
        } else {
            SecItemAdd(item.merging(fields) { $1 } as CFDictionary, nil)
        }
    }

    func token(for url: String) -> String? {
        var item = query(url)
        item[kSecReturnData as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        guard SecItemCopyMatching(item as CFDictionary, &found) == errSecSuccess, let data = found as? Data else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    func forgetToken(for url: String) {
        SecItemDelete(query(url) as CFDictionary)
    }

    /// The accessibility class the token for `url` was kept with, for the
    /// tests.
    func tokenAccessibility(for url: String) -> String? {
        var item = query(url)
        item[kSecReturnAttributes as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        guard SecItemCopyMatching(item as CFDictionary, &found) == errSecSuccess,
            let attributes = found as? [String: Any]
        else { return nil }
        return attributes[kSecAttrAccessible as String] as? String
    }

    private func query(_ url: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: url,
        ]
    }

    // ---- snapshots (MOB-102)

    func snapshot(for url: String) -> Snapshot? {
        guard let data = try? Data(contentsOf: snapshotFile(url)) else { return nil }
        return try? JSONDecoder.store.decode(Snapshot.self, from: data)
    }

    func keep(_ snapshot: Snapshot, for url: String) {
        try? FileManager.default.createDirectory(at: snapshots, withIntermediateDirectories: true)
        if let data = try? JSONEncoder.store.encode(snapshot) {
            try? data.write(to: snapshotFile(url), options: .atomic)
        }
    }

    func forgetSnapshot(for url: String) {
        try? FileManager.default.removeItem(at: snapshotFile(url))
    }

    /// A machine's snapshot file, named for its URL in a form any file
    /// system takes.
    private func snapshotFile(_ url: String) -> URL {
        let name = Data(url.utf8).base64EncodedString()
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "+", with: "-")
        return snapshots.appending(path: "\(name).json")
    }

    // ---- starting over

    /// Every machine, token and snapshot gone: what a debug build's
    /// `-NodusForgetMachines` does before a UI test.
    func forgetEverything() {
        let every: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service]
        SecItemDelete(every as CFDictionary)
        try? FileManager.default.removeItem(at: folder)
    }
}

extension JSONEncoder {
    /// How the store writes its files: dates as seconds since the epoch.
    static var store: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .secondsSince1970
        return encoder
    }
}

extension JSONDecoder {
    static var store: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .secondsSince1970
        return decoder
    }
}
