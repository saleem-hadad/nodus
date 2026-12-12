import Foundation

// The domain's JSON as the machine sends it (27 MOB-192): `nodus_domain` and
// `nodus_wire` values, named as their serde forms name them. The Rust test
// crates/nodus-mobile/tests/fixtures.rs writes apps/ios/Fixtures from the real
// values, and NodusKitTests decode them, so a change on one side that the
// other doesn't follow fails a test.
//
// Fields the phone doesn't read are left out, since decoding skips them. The
// domain's string unions are open structs, not enums, so a newer machine's
// new value still decodes.

/// A string from one of the domain's unions, keeping values this version
/// doesn't know.
public protocol OpenString: RawRepresentable, Codable, Hashable, Sendable, ExpressibleByStringLiteral
where RawValue == String {
    init(rawValue: String)
}

extension OpenString {
    public init(stringLiteral value: String) {
        self.init(rawValue: value)
    }
}

/// What `GET /api/hello` answers (`nodus_wire::Hello`, SRV-022).
public struct Hello: Codable, Hashable, Sendable {
    public var name: String
    public var kind: MachineKind
    public var version: String
    public var `protocol`: Int
    public var needsSetup: Bool
    public var features: [String]
    public var calls: Bool

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        name = try fields.decode(String.self, forKey: .name)
        // A server leaves these out (MOB-041, SRV-222, SRV-187).
        kind = try fields.decodeIfPresent(MachineKind.self, forKey: .kind) ?? .server
        version = try fields.decode(String.self, forKey: .version)
        `protocol` = try fields.decode(Int.self, forKey: .protocol)
        needsSetup = try fields.decode(Bool.self, forKey: .needsSetup)
        features = try fields.decodeIfPresent([String].self, forKey: .features) ?? []
        calls = try fields.decodeIfPresent(Bool.self, forKey: .calls) ?? false
    }
}

/// What kind of board machine answers (MOB-041).
public struct MachineKind: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    public static let server: Self = "server"
    public static let mac: Self = "mac"
}

/// A project on a machine (`nodus_domain::Project`).
public struct Project: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    /// The folder on its machine.
    public var repoPath: String
    public var color: FolderColor
    public var createdAt: Double
    public var openedAt: Double?
    public var groupId: String?
    public var focused: Bool?
    public var archived: Bool?
    /// Each new card runs in a worktree of its own (SESS-217).
    public var worktrees: Bool?
}

/// The colours a project, section or note can have.
public struct FolderColor: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    public static let blue: Self = "blue"
    public static let purple: Self = "purple"
    public static let pink: Self = "pink"
    public static let red: Self = "red"
    public static let orange: Self = "orange"
    public static let yellow: Self = "yellow"
    public static let green: Self = "green"
    public static let graphite: Self = "graphite"
}

/// A project's counts, as `projects:stats` gives them by project id.
public struct ProjectStats: Codable, Hashable, Sendable {
    public var total: Int
    public var active: Int
    public var working: Int
    public var waiting: Int
    public var running: RunningCounts
}

public struct RunningCounts: Codable, Hashable, Sendable {
    /// Claude sessions drawn as cards.
    public var sessions: Int
    /// Claude sessions not drawn: views' brains and action runs.
    public var background: Int
    /// Terminal cards' shells.
    public var terminals: Int
}

/// One thing that needs the user (`nodus_domain::Need`, MOB-060).
public struct Need: Codable, Hashable, Sendable {
    public var kind: NeedKind
    public var projectId: String
    public var projectName: String
    /// The session to open.
    public var sessionId: String?
    public var ticketId: String?
    public var viewId: String?
    public var title: String
    /// When it began needing the user, in ms since the epoch.
    public var since: Double
}

/// Why something needs the user (MOB-061).
public struct NeedKind: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    /// Claude waiting on them: a permission ask, a question or a picker.
    public static let waiting: Self = "waiting"
    /// An `ask` form or a page nobody has answered.
    public static let form: Self = "form"
    /// A ticket that needs them.
    public static let ticket: Self = "ticket"
    /// A view whose brain waits on them.
    public static let view: Self = "view"
}

/// A Claude session's state.
public struct SessionStatus: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    public static let working: Self = "working"
    public static let waiting: Self = "waiting"
    public static let done: Self = "done"
}

/// What a card runs.
public struct SessionKind: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    public static let claude: Self = "claude"
    public static let terminal: Self = "terminal"
}

/// What `board:load` answers (`nodus_domain::BoardSnapshot`): for now, the
/// project and its cards. Later slices read the rest of the board.
public struct BoardSnapshot: Codable, Hashable, Sendable {
    public var project: Project
    public var cards: [SessionCard]
}

/// A card on the board (`nodus_domain::SessionCard`, its node's fields
/// flattened in): what the phone lists of a session.
public struct SessionCard: Codable, Hashable, Sendable, Identifiable {
    public var id: String { sessionId }

    public var sessionId: String
    /// None on cards from before terminals, which are Claude's.
    public var kind: SessionKind?
    public var archived: Bool
    /// The user's title, over the transcript's.
    public var title: String?
    /// The action it's a run of: runs aren't drawn.
    public var runOf: String?
    /// The view it's the brain of: brains aren't drawn, their views are.
    public var viewOf: String?
    public var createdAt: Double
    /// The rail it works for (RAIL-003), kept off the board.
    public var rail: String?
    /// Inside the board's coordinator (COORD-004), kept off the board.
    public var inside: Bool?
    /// A doc's Claude (DOC-083), kept off the board.
    public var docOf: String?
    /// Behind an answer bubble (ASK-050), kept off the board.
    public var answerBubble: Bool?
    public var meta: SessionMeta?
    public var status: SessionStatus
    /// A claude process runs for it.
    public var live: Bool
}

/// What's read from a session's transcript (`nodus_domain::SessionMeta`).
public struct SessionMeta: Codable, Hashable, Sendable {
    public var title: String
    /// Claude's last words, cut short: the card's last line.
    public var lastAssistantText: String?
    public var updatedAt: Double
}

/// A prompt waiting for a session's turn to end (QUEUE-013).
public struct QueuedPrompt: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var text: String
    /// When it was queued, in ms since the epoch.
    public var at: Double
}

/// What a session's transcript gained since a read of it, as raw JSON
/// lines: what `session:chat` answers (SRV-166).
public struct ChatChunk: Codable, Hashable, Sendable {
    /// The file the text is from, named for the next read.
    public var file: String
    /// The text starts the chat over (CHAT-003).
    public var restart: Bool
    /// Whole lines, each ending in a newline.
    public var text: String
    /// Where the next read starts, in bytes.
    public var offset: UInt64
    /// There's more to read at once.
    public var more: Bool

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        file = try fields.decode(String.self, forKey: .file)
        restart = try fields.decodeIfPresent(Bool.self, forKey: .restart) ?? false
        text = try fields.decode(String.self, forKey: .text)
        offset = try fields.decode(UInt64.self, forKey: .offset)
        more = try fields.decodeIfPresent(Bool.self, forKey: .more) ?? false
    }
}

/// What a recording came back as, from a Mac's `voice:transcribe`
/// (MOB-038): the words, or why there are none.
public enum TranscribeResult: Decodable, Hashable, Sendable {
    case text(String)
    case failed(error: String, keyProblem: Bool)

    private enum CodingKeys: String, CodingKey {
        case text, error, keyProblem
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        if let text = try fields.decodeIfPresent(String.self, forKey: .text) {
            self = .text(text)
        } else {
            let keyProblem = try fields.decodeIfPresent(Bool.self, forKey: .keyProblem) ?? false
            self = .failed(error: try fields.decode(String.self, forKey: .error), keyProblem: keyProblem)
        }
    }
}

/// The machine's news for every member, such as a device signing in
/// (SRV-042).
public struct Notice: Codable, Hashable, Sendable {
    public var kind: String
    public var message: String
}

/// One of the machine's events (`nodus_domain::Event`), `{ "ev", "p" }`: the
/// ones the app reads, and the rest by name.
public enum MachineEvent: Decodable, Hashable, Sendable {
    /// A session started working, needs the user, or finished.
    case status(sessionId: String, status: SessionStatus, live: Bool)
    /// What needs the user changed: the whole list again (MOB-069).
    case needs([Need])
    /// A session's queued prompts changed.
    case queue(sessionId: String, items: [QueuedPrompt])
    /// A board changed.
    case boardChanged(projectId: String)
    /// A project was added or changed.
    case projectsChanged
    /// Who else is on a server's board, the whole list again (SRV-180,
    /// MOB-205).
    case presence(projectId: String, peers: [PresencePeer])
    /// Who's in a server board's call, the whole list again (SRV-192,
    /// MOB-241).
    case call(CallRoster)
    /// One the app doesn't read, by its name.
    case other(String)

    private enum CodingKeys: String, CodingKey {
        case ev, p
    }

    private enum Fields: String, CodingKey {
        case sessionId, status, live, needs, items, projectId, project, peers
    }

    public init(from decoder: any Decoder) throws {
        let frame = try decoder.container(keyedBy: CodingKeys.self)
        let name = try frame.decode(String.self, forKey: .ev)
        let fields = { try frame.nestedContainer(keyedBy: Fields.self, forKey: .p) }
        switch name {
        case "status":
            let p = try fields()
            self = .status(
                sessionId: try p.decode(String.self, forKey: .sessionId),
                status: try p.decode(SessionStatus.self, forKey: .status),
                live: try p.decode(Bool.self, forKey: .live)
            )
        case "needs":
            self = .needs(try fields().decode([Need].self, forKey: .needs))
        case "queue":
            let p = try fields()
            self = .queue(
                sessionId: try p.decode(String.self, forKey: .sessionId),
                items: try p.decode([QueuedPrompt].self, forKey: .items)
            )
        case "board-changed":
            self = .boardChanged(projectId: try fields().decode(String.self, forKey: .projectId))
        case "projects-changed":
            self = .projectsChanged
        case "presence":
            let p = try fields()
            self = .presence(
                projectId: try p.decode(String.self, forKey: .project),
                peers: try p.decode([PresencePeer].self, forKey: .peers))
        case "call":
            self = .call(try frame.decode(CallRoster.self, forKey: .p))
        default:
            self = .other(name)
        }
    }
}
