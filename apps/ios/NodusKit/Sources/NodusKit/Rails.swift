import Foundation

/// A rail as the Rails tab shows it (27 MOB-180…MOB-182), read from its
/// board in Rust by the Mac's own rules (`rails_at_a_glance`): its name, its
/// counts, what its footer says, and its tickets in needs order.
public struct RailGlance: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    /// `2 waiting`, `1 working`, `1 needs you`, `4 done`: the parts there
    /// are some of, or `No tickets yet`.
    public var counts: [RailCount]
    /// Paused, at the usage limit, or waiting for the server's host
    /// (MOB-181); none while it runs as it should.
    public var footer: RailFooter?
    /// Its tickets row by row, each under what it needs (23 RAIL-041), then
    /// the places of those that moved on.
    public var tickets: [TicketGlance]
}

/// One part of a rail's counts.
public struct RailCount: Codable, Hashable, Sendable {
    public var text: String
    /// `1 needs you`, drawn in the waiting colour.
    public var needsYou: Bool?
}

/// What a rail's footer says (MOB-181, 23 RAIL-025).
public struct RailFooter: Codable, Hashable, Sendable {
    public var text: String
    /// Drawn in the waiting colour: `Waiting for nodus-host to restart`.
    public var waiting: Bool?
}

/// A ticket on a rail, or the place of one that moved on (MOB-180).
public struct TicketGlance: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    /// `T-41` (TICKET-002).
    public var label: String
    public var title: String
    public var status: TicketStatus
    /// What it's doing, as its card on the Mac says it (TICKET-020):
    /// `Waiting for T-40`, `Working`, `Needs you: <reason>`.
    public var state: String
    /// It needs you: Retry and Mark done (MOB-183).
    public var needsYou: Bool?
    /// It waits for what it needs (RAIL-046).
    public var unmet: Bool?
    /// The session a tap opens, its last (MOB-182); none before it starts.
    public var sessionId: String?
}

/// A ticket's state (`nodus_domain::TicketStatus`), or `movedOn` for the
/// place of one that went on to another rail (RAIL-048).
public struct TicketStatus: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    public static let waiting: Self = "waiting"
    public static let working: Self = "working"
    public static let checking: Self = "checking"
    public static let needsYou: Self = "needsYou"
    public static let done: Self = "done"
    public static let movedOn: Self = "movedOn"
}

extension RailGlance {
    /// The rails of a board, from its `board:load` answer as JSON, oldest
    /// first. `now` says when a rail paused at the usage limit goes on.
    public static func of(board: String, now: Date = .now) throws -> [RailGlance] {
        let read = try railsAtAGlance(board: board, now: now.timeIntervalSince1970 * 1000)
        return try Wire.decode([RailGlance].self, from: read)
    }
}

/// A project's board as `board:load` answers it, with its rails read for
/// the Rails tab (MOB-180) and the board as the Board tab draws it
/// (MOB-200): each nil when it can't be. Its answer as it came, `json`,
/// is what an iPad changes (MOB-228).
public struct LoadedBoard: Sendable {
    public var json: String
    public var board: BoardSnapshot
    public var rails: [RailGlance]?
    public var scene: BoardScene?
}

extension MachineConnection {
    /// Reads a project's board (MOB-116), and its rails (MOB-180) and its
    /// drawing (MOB-200) from the same answer.
    public func board(_ projectId: String) async throws -> LoadedBoard {
        let answer = try await machine.call(name: "board:load", args: Wire.encode(["projectId": projectId]))
        return LoadedBoard(
            json: answer,
            board: try Wire.decode(BoardSnapshot.self, from: answer),
            rails: try? RailGlance.of(board: answer),
            scene: try? BoardScene.of(board: answer))
    }

    /// Settles a ticket that needs you (MOB-183): Retry (`rails:retry`), or
    /// Mark done (`rails:mark-done`), whose rail then moves on.
    public func retry(ticket: String, in projectId: String) async throws {
        _ = try await machine.call(
            name: "rails:retry", args: Wire.encode(["projectId": projectId, "ticketId": ticket]))
    }

    public func markDone(ticket: String, in projectId: String) async throws {
        _ = try await machine.call(
            name: "rails:mark-done", args: Wire.encode(["projectId": projectId, "ticketId": ticket]))
    }
}
