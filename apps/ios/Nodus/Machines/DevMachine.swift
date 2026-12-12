import SwiftUI

/// A machine a debug build connects to with no pairing (27 MOB-196), given
/// at launch: `-NodusDevMachine <url> -NodusDevToken <token>`. The token is
/// `dev` when it's left out, the fake machine's (MOB-197) and a server's
/// `--dev-token` default. `-NodusDevMachine` can come more than once, for a
/// Mac and a server at once, each with the one token.
struct DevMachine: Equatable, Sendable {
    var url: String
    var token: String

    /// The first one these launch arguments name, if they name one.
    init?(arguments: [String]) {
        guard let first = Self.all(arguments: arguments).first else { return nil }
        self = first
    }

    /// Every one these launch arguments name, in their order. A release
    /// build takes none.
    static func all(arguments: [String]) -> [DevMachine] {
        #if DEBUG
            func values(_ flag: String) -> [String] {
                arguments.indices.compactMap { at in
                    guard arguments[at] == flag, at + 1 < arguments.count else { return nil }
                    let value = arguments[at + 1].trimmingCharacters(in: .whitespaces)
                    return value.isEmpty ? nil : value
                }
            }
            let token = values("-NodusDevToken").first ?? "dev"
            return values("-NodusDevMachine").map { DevMachine(url: $0, token: token) }
        #else
            return []
        #endif
    }

    init(url: String, token: String) {
        self.url = url
        self.token = token
    }
}

/// The appearance a debug build is told to take at launch, over the
/// system's: `-NodusAppearance light|dark`. UI tests' screenshots use it,
/// since a simulator can take its time over the system's, or miss it.
enum DevAppearance {
    static func from(arguments: [String]) -> ColorScheme? {
        #if DEBUG
            guard let at = arguments.firstIndex(of: "-NodusAppearance"), at + 1 < arguments.count else { return nil }
            switch arguments[at + 1] {
            case "light": return .light
            case "dark": return .dark
            default: return nil
            }
        #else
            return nil
        #endif
    }
}

/// What else a debug build takes at launch.
enum DevFlags {
    /// `-NodusCannedMic [denied]`: the mic records half a second of silence
    /// with no microphone, for UI tests (MOB-129); `denied` stands for a
    /// microphone that isn't allowed (MOB-130).
    enum CannedMic: Equatable {
        case allowed, denied
    }

    static func cannedMic(arguments: [String]) -> CannedMic? {
        #if DEBUG
            guard let at = arguments.firstIndex(of: "-NodusCannedMic") else { return nil }
            return at + 1 < arguments.count && arguments[at + 1] == "denied" ? .denied : .allowed
        #else
            return nil
        #endif
    }

    /// `-NodusCannedCall [denied]`: a board's call hears a stand-in voice
    /// and plays to nothing, with no microphone or speaker, for UI tests
    /// (MOB-244); `denied` stands for a microphone that isn't allowed
    /// (MOB-252).
    enum CannedCall: Equatable {
        case allowed, denied
    }

    static func cannedCall(arguments: [String]) -> CannedCall? {
        #if DEBUG
            guard let at = arguments.firstIndex(of: "-NodusCannedCall") else { return nil }
            return at + 1 < arguments.count && arguments[at + 1] == "denied" ? .denied : .allowed
        #else
            return nil
        #endif
    }

    /// `-NodusForgetMachines`: every paired machine, token and snapshot is
    /// forgotten before the app starts, so a UI test starts from nothing.
    static func forgetMachines(arguments: [String]) -> Bool {
        #if DEBUG
            arguments.contains("-NodusForgetMachines")
        #else
            false
        #endif
    }
}
