import SwiftUI

/// A machine a debug build connects to with no pairing (27 MOB-196), given
/// at launch: `-NodusDevMachine <url> -NodusDevToken <token>`. The token is
/// `dev` when it's left out, the fake machine's (MOB-197) and a server's
/// `--dev-token` default.
struct DevMachine: Equatable, Sendable {
    var url: String
    var token: String

    /// The one these launch arguments name, if they name one. A release
    /// build takes none.
    init?(arguments: [String]) {
        #if DEBUG
            func value(_ flag: String) -> String? {
                guard let at = arguments.firstIndex(of: flag), at + 1 < arguments.count else { return nil }
                let value = arguments[at + 1].trimmingCharacters(in: .whitespaces)
                return value.isEmpty ? nil : value
            }
            guard let url = value("-NodusDevMachine") else { return nil }
            self.init(url: url, token: value("-NodusDevToken") ?? "dev")
        #else
            return nil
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
