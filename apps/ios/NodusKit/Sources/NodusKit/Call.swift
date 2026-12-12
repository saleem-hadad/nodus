import Foundation

/// Who's in a server board's call (SRV-192, MOB-241): everyone, in the order
/// they joined; none once it's empty.
public struct CallRoster: Codable, Hashable, Sendable {
    /// The project whose board's call it is.
    public var project: String
    public var people: [CallPerson]

    public init(project: String, people: [CallPerson]) {
        self.project = project
        self.people = people
    }
}

/// Someone in a board's call: one of a member's devices (SRV-192).
public struct CallPerson: Codable, Hashable, Sendable, Identifiable {
    /// Their slot, which no one else in the call has.
    public var id: UInt8 { slot }
    /// Their GitHub login.
    public var login: String
    public var device: String
    /// The slot their audio carries: the phone's own is its call's.
    public var slot: UInt8
    /// The board their app has open, by its project; nil on none. They're
    /// shown dimmed while it isn't the call's (MOB-247).
    public var board: String?
    /// Their voice prompt is recording: they're talking to Claude (UI-348).
    public var prompting: Bool

    public init(login: String, device: String, slot: UInt8, board: String? = nil, prompting: Bool = false) {
        self.login = login
        self.device = device
        self.slot = slot
        self.board = board
        self.prompting = prompting
    }

    private enum CodingKeys: String, CodingKey {
        case login, device, slot, board, prompting
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        login = try fields.decode(String.self, forKey: .login)
        device = try fields.decode(String.self, forKey: .device)
        slot = try fields.decode(UInt8.self, forKey: .slot)
        board = try fields.decodeIfPresent(String.self, forKey: .board)
        // A server from before prompting leaves it out.
        prompting = try fields.decodeIfPresent(Bool.self, forKey: .prompting) ?? false
    }

    /// Their colour, `#rrggbb`, as the board's presence draws them (SRV-181).
    public var color: String {
        loginColor(login: login)
    }
}

/// What a `PhoneCall` hears, in the order it happened.
public enum CallUpdate: Sendable {
    /// Its state changed: getting in, muting, levels moving.
    case changed(CallState)
    /// It ended for good, and why, in words to show; nil after Leave.
    case ended(String?)
}

/// The phone in one server board's call (MOB-242), from Join until it ends.
/// The Rust `CallLink` does the work: the call socket, UDP and its fallback,
/// voice detection, Opus, the jitter buffers and the mix (MOB-244, MOB-245).
/// The app's audio engine hands it the microphone and plays what it gives.
public final class PhoneCall: Sendable {
    public let link: CallLink
    /// Its state as it changes, then how it ended. It finishes once it has.
    public let updates: AsyncStream<CallUpdate>

    /// Joins `project`'s call on `machine`, muted. It throws, in the
    /// machine's words, while the machine isn't connected or has no calls;
    /// the server turning it down comes as its end.
    public init(machine: MachineConnection, project: String) throws {
        let (updates, continuation) = AsyncStream.makeStream(of: CallUpdate.self)
        self.updates = updates
        link = try CallLink.join(machine: machine.machine, projectId: project, listener: CallEars(continuation))
    }

    public var project: String { link.projectId() }

    /// What the microphone heard just now, mono, at `rate`.
    public func input(_ samples: [Float], rate: Double) {
        link.input(samples: samples, rate: UInt32(rate.rounded()))
    }

    /// The call's mix for the speaker: `count` samples, 48 kHz mono.
    public func output(_ count: Int) -> [Float] {
        link.output(count: UInt32(count))
    }

    public func setMuted(_ muted: Bool) {
        link.setMuted(muted: muted)
    }

    /// A voice prompt started or stopped recording (MOB-248).
    public func setPrompting(_ prompting: Bool) {
        link.setPrompting(prompting: prompting)
    }

    /// Out of the call: `updates` ends with `.ended(nil)`.
    public func leave() {
        link.leave()
    }

    /// The rate the call's audio is at, both ways: 48 kHz mono, as the
    /// Mac's (`nodus_mobile::CALL_RATE`).
    public static let rate: Double = 48_000
}

/// Hands what the Rust call hears to the stream, from its threads.
private final class CallEars: CallListener {
    let continuation: AsyncStream<CallUpdate>.Continuation

    init(_ continuation: AsyncStream<CallUpdate>.Continuation) {
        self.continuation = continuation
    }

    deinit {
        continuation.finish()
    }

    func changed(state: CallState) {
        continuation.yield(.changed(state))
    }

    func ended(message: String?) {
        continuation.yield(.ended(message))
        continuation.finish()
    }
}
