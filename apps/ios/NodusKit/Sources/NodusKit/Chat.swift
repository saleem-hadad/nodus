import Foundation

/// A session's chat on its machine (27 MOB-120), read through the Rust
/// `ChatReader`: the machine's `session:chat` chunks (SRV-166) become the
/// Mac's chat entries, and this gives the newest of them.
public final class SessionChat: Sendable {
    let reader: ChatReader

    public init(_ connection: MachineConnection, projectId: String, sessionId: String) {
        reader = ChatReader(machine: connection.machine, projectId: projectId, sessionId: sessionId)
    }

    /// Reads what the transcript gained since the last read, all of it,
    /// and says whether the chat changed. It throws a `MachineError` when
    /// the machine doesn't answer; what was read before stays.
    public func read() async throws -> Bool {
        try await reader.read()
    }

    /// The newest `count` entries, oldest first, with how many there are.
    public func newest(_ count: Int) throws -> ChatPage {
        try Wire.decode(ChatPage.self, from: reader.newest(count: UInt32(clamping: count)))
    }
}

/// Some of a chat's entries: the newest, as many as were asked for.
public struct ChatPage: Codable, Hashable, Sendable {
    /// How many entries the chat has, shown or not.
    public var total: Int
    public var entries: [ChatEntry]
    /// What each of the user's messages among them shows, by its id, as the
    /// Mac's chat draws it; the answers to a form or a page aren't in it.
    public var shown: [String: Shown]
    /// What each visual and form among them shows, by its id, read as the
    /// Mac's chat reads it (MOB-140, MOB-141).
    public var shows: [String: Show]

    public init(total: Int, entries: [ChatEntry], shown: [String: Shown] = [:], shows: [String: Show] = [:]) {
        self.total = total
        self.entries = entries
        self.shown = shown
        self.shows = shows
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        total = try fields.decode(Int.self, forKey: .total)
        entries = try fields.decode([ChatEntry].self, forKey: .entries)
        shown = try fields.decodeIfPresent([String: Shown].self, forKey: .shown) ?? [:]
        shows = try fields.decodeIfPresent([String: Show].self, forKey: .shows) ?? [:]
    }
}

/// What one of the user's messages shows (CHAT-005): the words typed,
/// without the context a mention or an attachment added, what it carried,
/// and what the board told a coordinator (COORD-052).
public struct Shown: Codable, Hashable, Sendable {
    /// Empty when it only carried things, or is the board's.
    public var words: String
    public var carried: [Carried]
    public var board: [BoardLine]

    public init(words: String, carried: [Carried] = [], board: [BoardLine] = []) {
        self.words = words
        self.carried = carried
        self.board = board
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        words = try fields.decode(String.self, forKey: .words)
        carried = try fields.decodeIfPresent([Carried].self, forKey: .carried) ?? []
        board = try fields.decodeIfPresent([BoardLine].self, forKey: .board) ?? []
    }

    /// Something a message carried, by name (CHAT-069).
    public struct Carried: Codable, Hashable, Sendable {
        /// `picture`, `file`, `tab` or `text`.
        public var kind: String
        public var name: String
    }

    /// A line of what the board told a coordinator, or a coordinator told
    /// a member.
    public struct BoardLine: Codable, Hashable, Sendable {
        public var sessionId: String?
        public var title: String
        public var text: String
    }
}

/// One thing a session's chat shows, in transcript order
/// (`nodus_domain::ChatEntry`, CHAT-005…CHAT-017), by its `kind`.
public enum ChatEntry: Codable, Hashable, Sendable, Identifiable {
    /// Something the user said: typed, queued, sent while Claude worked, or
    /// a form's or page's answers.
    case user(User)
    /// Claude's words, as Markdown.
    case words(Words)
    /// A tool Claude called, in a line.
    case tool(Tool)
    /// A chart, stats, a table or text laid out (`show_visual`).
    case visual(Visual)
    /// Questions for the user (`ask`).
    case questions(Questions)
    /// A page Claude put on the board (`show_page`, `create_view`).
    case page(Page)
    /// A consultation with one of the project's consultants (CONS-034).
    case consult(Consult)
    /// Something Claude Code noted: an interrupt, a summary, a task.
    case notice(Notice)
    /// The API error Claude's turn ended on (CHAT-016).
    case apiError(APIError)
    /// A kind from a newer machine, which this version doesn't draw.
    case other(Other)

    public struct User: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var text: String
        /// Handed over from the queue when Claude's turn ended (CHAT-006).
        public var queued: Bool
        /// Sent while Claude worked, taken at its next step (CHAT-050).
        public var midTurn: Bool
        /// The answers it carries, when it answers a form or a page (CHAT-007).
        public var answers: Answers?

        public init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            id = try fields.decode(String.self, forKey: .id)
            at = try fields.decode(Double.self, forKey: .at)
            text = try fields.decode(String.self, forKey: .text)
            queued = try fields.decodeIfPresent(Bool.self, forKey: .queued) ?? false
            midTurn = try fields.decodeIfPresent(Bool.self, forKey: .midTurn) ?? false
            answers = try fields.decodeIfPresent(Answers.self, forKey: .answers)
        }
    }

    public struct Words: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var markdown: String
    }

    public struct Tool: Codable, Hashable, Sendable {
        /// The call's `tool_use` id.
        public var id: String
        public var at: Double
        /// As Claude Code names it, `mcp__…` taken off.
        public var name: String
        /// What it acted on: a command, a pattern, a file's name.
        public var detail: String
        public var failed: Bool
        /// Its result has come in.
        public var done: Bool
        /// The lines an edit or a write adds and takes away (CHAT-047).
        public var changes: LineChanges?

        public init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            id = try fields.decode(String.self, forKey: .id)
            at = try fields.decode(Double.self, forKey: .at)
            name = try fields.decode(String.self, forKey: .name)
            detail = try fields.decodeIfPresent(String.self, forKey: .detail) ?? ""
            failed = try fields.decodeIfPresent(Bool.self, forKey: .failed) ?? false
            done = try fields.decodeIfPresent(Bool.self, forKey: .done) ?? false
            changes = try fields.decodeIfPresent(LineChanges.self, forKey: .changes)
        }
    }

    public struct Visual: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var spec: JSONValue
    }

    public struct Questions: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var spec: JSONValue
        /// The answers sent, once the transcript shows them.
        public var answered: JSONValue?
    }

    public struct Page: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var title: String
        public var viewId: String?
        public var answered: JSONValue?
    }

    public struct Consult: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var consult: Consultation
    }

    public struct Notice: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var text: String
    }

    public struct APIError: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var text: String
        /// Another request can get past it, so Claude can carry on.
        public var passing: Bool

        public init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            id = try fields.decode(String.self, forKey: .id)
            at = try fields.decode(Double.self, forKey: .at)
            text = try fields.decode(String.self, forKey: .text)
            passing = try fields.decodeIfPresent(Bool.self, forKey: .passing) ?? false
        }
    }

    public struct Other: Codable, Hashable, Sendable {
        public var id: String
        public var at: Double
        public var kind: String

        enum CodingKeys: String, CodingKey {
            case id, at, kind
        }
    }

    public var id: String {
        switch self {
        case .user(let e): e.id
        case .words(let e): e.id
        case .tool(let e): e.id
        case .visual(let e): e.id
        case .questions(let e): e.id
        case .page(let e): e.id
        case .consult(let e): e.id
        case .notice(let e): e.id
        case .apiError(let e): e.id
        case .other(let e): e.id
        }
    }

    /// When it was written, in ms since the epoch; 0 when the line had no time.
    public var at: Double {
        switch self {
        case .user(let e): e.at
        case .words(let e): e.at
        case .tool(let e): e.at
        case .visual(let e): e.at
        case .questions(let e): e.at
        case .page(let e): e.at
        case .consult(let e): e.at
        case .notice(let e): e.at
        case .apiError(let e): e.at
        case .other(let e): e.at
        }
    }

    private enum Kind: String, CodingKey {
        case kind
    }

    public init(from decoder: any Decoder) throws {
        let kind = try decoder.container(keyedBy: Kind.self).decode(String.self, forKey: .kind)
        switch kind {
        case "user": self = .user(try User(from: decoder))
        case "text": self = .words(try Words(from: decoder))
        case "tool": self = .tool(try Tool(from: decoder))
        case "visual": self = .visual(try Visual(from: decoder))
        case "questions": self = .questions(try Questions(from: decoder))
        case "page": self = .page(try Page(from: decoder))
        case "consult": self = .consult(try Consult(from: decoder))
        case "notice": self = .notice(try Notice(from: decoder))
        case "error": self = .apiError(try APIError(from: decoder))
        default:
            let fields = try decoder.container(keyedBy: Other.CodingKeys.self)
            self = .other(
                Other(
                    id: try fields.decode(String.self, forKey: .id),
                    at: try fields.decodeIfPresent(Double.self, forKey: .at) ?? 0, kind: kind))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: Kind.self)
        switch self {
        case .user(let e):
            try fields.encode("user", forKey: .kind)
            try e.encode(to: encoder)
        case .words(let e):
            try fields.encode("text", forKey: .kind)
            try e.encode(to: encoder)
        case .tool(let e):
            try fields.encode("tool", forKey: .kind)
            try e.encode(to: encoder)
        case .visual(let e):
            try fields.encode("visual", forKey: .kind)
            try e.encode(to: encoder)
        case .questions(let e):
            try fields.encode("questions", forKey: .kind)
            try e.encode(to: encoder)
        case .page(let e):
            try fields.encode("page", forKey: .kind)
            try e.encode(to: encoder)
        case .consult(let e):
            try fields.encode("consult", forKey: .kind)
            try e.encode(to: encoder)
        case .notice(let e):
            try fields.encode("notice", forKey: .kind)
            try e.encode(to: encoder)
        case .apiError(let e):
            try fields.encode("error", forKey: .kind)
            try e.encode(to: encoder)
        case .other(let e):
            // Its own kind is in it.
            try e.encode(to: encoder)
        }
    }
}

/// The answers to a form in the chat, or to a page on the board, as they
/// went to Claude (`nodus_domain::Answers`, CHAT-007).
public struct Answers: Codable, Hashable, Sendable {
    /// The form's id, or the page's view id.
    public var to: String
    public var title: String
    /// What was picked and typed, by question.
    public var answers: JSONValue
}

/// How many lines a call that changes a file adds and takes away.
public struct LineChanges: Codable, Hashable, Sendable {
    public var added: Int
    public var removed: Int
}

/// A consultation (`nodus_domain::Consult`, CONS-034): the consultant asked,
/// and each round with it.
public struct Consultation: Codable, Hashable, Sendable {
    /// The consultant's name, as its folder names it: `ux`.
    public var consultant: String
    public var rounds: [Round]

    public struct Round: Codable, Hashable, Sendable {
        public var ask: String
        public var answer: String?
        /// The asker's call failed, with its error's first line.
        public var failed: String?
        /// The copy stopped without answering.
        public var stopped: Bool

        public init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            ask = try fields.decode(String.self, forKey: .ask)
            answer = try fields.decodeIfPresent(String.self, forKey: .answer)
            failed = try fields.decodeIfPresent(String.self, forKey: .failed)
            stopped = try fields.decodeIfPresent(Bool.self, forKey: .stopped) ?? false
        }
    }
}

/// Any JSON: a chart's or a form's spec, a form's answers.
public enum JSONValue: Codable, Hashable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public init(from decoder: any Decoder) throws {
        let value = try decoder.singleValueContainer()
        if value.decodeNil() {
            self = .null
        } else if let bool = try? value.decode(Bool.self) {
            self = .bool(bool)
        } else if let number = try? value.decode(Double.self) {
            self = .number(number)
        } else if let string = try? value.decode(String.self) {
            self = .string(string)
        } else if let array = try? value.decode([JSONValue].self) {
            self = .array(array)
        } else {
            self = .object(try value.decode([String: JSONValue].self))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var value = encoder.singleValueContainer()
        switch self {
        case .null: try value.encodeNil()
        case .bool(let bool): try value.encode(bool)
        case .number(let number): try value.encode(number)
        case .string(let string): try value.encode(string)
        case .array(let array): try value.encode(array)
        case .object(let object): try value.encode(object)
        }
    }

    public subscript(key: String) -> JSONValue? {
        if case .object(let object) = self { object[key] } else { nil }
    }

    public var string: String? {
        if case .string(let string) = self { string } else { nil }
    }

    /// How an answer reads in a line: a string as it is, a list joined with
    /// commas, a number without a needless `.0`.
    public var text: String {
        switch self {
        case .null: ""
        case .bool(let bool): bool ? "Yes" : "No"
        case .number(let number):
            number.rounded() == number && abs(number) < 1e15 ? String(Int64(number)) : String(number)
        case .string(let string): string
        case .array(let array): array.map(\.text).filter { !$0.isEmpty }.joined(separator: ", ")
        case .object(let object): object.keys.sorted().map { "\($0): \(object[$0]!.text)" }.joined(separator: ", ")
        }
    }
}
