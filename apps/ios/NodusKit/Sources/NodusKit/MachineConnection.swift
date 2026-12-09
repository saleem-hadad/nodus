import Foundation

/// One board machine the phone has paired with, a Nodus server or a Mac,
/// kept connected while the app holds it (27 MOB-101). The Rust `Machine`
/// does the work: the machine's proof (SRV-030), reconnecting (SRV-028)
/// and the calls' timeouts. This gives what it hears as `updates`, and
/// takes and gives Codable values.
public final class MachineConnection: Sendable {
    public let machine: Machine
    /// Status changes, events and notices, in the order they happened. It
    /// ends once the connection is closed.
    public let updates: AsyncStream<MachineUpdate>

    /// Starts connecting to `url` (`http://host:port`) with the device's
    /// token, and keeps at it until closed.
    public init(url: String, token: String) {
        let (updates, continuation) = AsyncStream.makeStream(of: MachineUpdate.self)
        self.updates = updates
        machine = Machine.connect(url: url, token: token, listener: Ears(continuation))
    }

    public var url: String { machine.url() }

    public var status: MachineStatus { machine.status() }

    /// The machine's last hello: its name, kind, version and features.
    public var hello: Hello? {
        machine.status().hello.flatMap { try? Wire.decode(Hello.self, from: $0) }
    }

    /// Makes the call `name` with `arguments` and decodes its answer. It
    /// throws a `MachineError` when the machine turns it down or doesn't
    /// answer, and a `DecodingError` when the answer doesn't fit.
    public func call<Answer: Decodable>(
        _ name: String, _ arguments: some Encodable, as _: Answer.Type = Answer.self
    ) async throws -> Answer {
        let answer = try await machine.call(name: name, args: Wire.encode(arguments))
        return try Wire.decode(Answer.self, from: answer)
    }

    /// Makes a call that takes no arguments, such as `projects:list`.
    public func call<Answer: Decodable>(_ name: String, as _: Answer.Type = Answer.self) async throws -> Answer {
        try await call(name, NoArguments(), as: Answer.self)
    }

    /// Gets these projects' events from now on, and no others' (SRV-026).
    public func watch(_ projects: [String]) {
        machine.watch(projects: projects)
    }

    /// Stops: the connection closes, calls waiting fail, and `updates` ends.
    public func close() {
        machine.close()
    }
}

/// What a `MachineConnection` hears.
public enum MachineUpdate: Sendable {
    case status(MachineStatus)
    case event(MachineEvent)
    case notice(Notice)
}

/// A call's arguments when it takes none: `{}`.
public struct NoArguments: Encodable, Sendable {
    public init() {}
}

/// The JSON the machine speaks, to and from the bindings' strings.
enum Wire {
    static func encode(_ value: some Encodable) throws -> String {
        String(decoding: try JSONEncoder().encode(value), as: UTF8.self)
    }

    static func decode<T: Decodable>(_ type: T.Type, from json: String) throws -> T {
        try JSONDecoder().decode(type, from: Data(json.utf8))
    }
}

/// Hands what the Rust machine hears to the stream, from its threads. An
/// event this version can't read is left out.
private final class Ears: MachineListener {
    let continuation: AsyncStream<MachineUpdate>.Continuation

    init(_ continuation: AsyncStream<MachineUpdate>.Continuation) {
        self.continuation = continuation
    }

    deinit {
        continuation.finish()
    }

    func status(status: MachineStatus) {
        continuation.yield(.status(status))
    }

    func event(event: String) {
        if let event = try? Wire.decode(MachineEvent.self, from: event) {
            continuation.yield(.event(event))
        }
    }

    func notice(notice: String) {
        if let notice = try? Wire.decode(Notice.self, from: notice) {
            continuation.yield(.notice(notice))
        }
    }
}
