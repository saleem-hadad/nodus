import Foundation

/// A change an iPad makes on a board (27 MOB-220…MOB-232), as Rust's
/// `change_board` takes it. Lengths are board units; Rust makes it by the
/// Mac's rules.
public enum BoardEdit: Encodable, Hashable, Sendable {
    /// Things dragged; a frame carries what's in it (MOB-222).
    case move(ids: [String], dx: Double, dy: Double)
    /// A corner dragged, the opposite one kept (MOB-223).
    case resize(id: String, corner: BoardCorner, dx: Double, dy: Double)
    /// Deleted; a card archived (MOB-224).
    case remove(id: String)
    /// A new note centred there (MOB-226).
    case addNote(x: Double, y: Double)
    /// A new shape centred there, at the Mac's size for the zoom (MOB-226).
    case addShape(shape: String, x: Double, y: Double, zoom: Double)
    /// A link between two things (MOB-225).
    case link(from: String, to: String)
    /// A note's or shape's words (MOB-227).
    case text(id: String, text: String)
    /// A pen stroke, flat x, y, drawn at the zoom (MOB-232).
    case ink(points: [Double], color: InkColor, zoom: Double)
    /// The eraser along a path (MOB-231).
    case erase(points: [Double], zoom: Double)

    private enum Key: String, CodingKey {
        case kind, ids, dx, dy, id, corner, x, y, shape, zoom, from, to, text, points, color
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        switch self {
        case .move(let ids, let dx, let dy):
            try c.encode("move", forKey: .kind)
            try c.encode(ids, forKey: .ids)
            try c.encode(dx, forKey: .dx)
            try c.encode(dy, forKey: .dy)
        case .resize(let id, let corner, let dx, let dy):
            try c.encode("resize", forKey: .kind)
            try c.encode(id, forKey: .id)
            try c.encode(corner, forKey: .corner)
            try c.encode(dx, forKey: .dx)
            try c.encode(dy, forKey: .dy)
        case .remove(let id):
            try c.encode("remove", forKey: .kind)
            try c.encode(id, forKey: .id)
        case .addNote(let x, let y):
            try c.encode("addNote", forKey: .kind)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
        case .addShape(let shape, let x, let y, let zoom):
            try c.encode("addShape", forKey: .kind)
            try c.encode(shape, forKey: .shape)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encode(zoom, forKey: .zoom)
        case .link(let from, let to):
            try c.encode("link", forKey: .kind)
            try c.encode(from, forKey: .from)
            try c.encode(to, forKey: .to)
        case .text(let id, let text):
            try c.encode("text", forKey: .kind)
            try c.encode(id, forKey: .id)
            try c.encode(text, forKey: .text)
        case .ink(let points, let color, let zoom):
            try c.encode("ink", forKey: .kind)
            try c.encode(points, forKey: .points)
            try c.encode(color, forKey: .color)
            try c.encode(zoom, forKey: .zoom)
        case .erase(let points, let zoom):
            try c.encode("erase", forKey: .kind)
            try c.encode(points, forKey: .points)
            try c.encode(zoom, forKey: .zoom)
        }
    }
}

/// The corner a resize handle sits on (MOB-223).
public enum BoardCorner: String, Codable, CaseIterable, Hashable, Sendable {
    case topLeft, topRight, bottomLeft, bottomRight
}

extension BoardCall: @unchecked Sendable {}

/// A change made on a board the iPad holds (MOB-228, MOB-233): the board
/// with it made, read for the tabs, the calls that make it on its machine,
/// and the calls that take it back.
public struct ChangedBoard: Sendable {
    public var loaded: LoadedBoard
    public var calls: [BoardCall]
    public var undo: [BoardCall]
    /// What it made: a new note's, shape's, link's or stroke's id.
    public var made: String?

    /// `edit` made on `board`, a `board:load` answer as JSON. It throws
    /// when the change can't be made there, in words to show.
    public init(_ edit: BoardEdit, on board: String, now: Date = .now) throws {
        try self.init(changeBoard(board: board, change: Wire.encode(edit), now: now.timeIntervalSince1970 * 1000), now: now)
    }

    /// `calls` made on `board` as they are: an undo's (MOB-233).
    public init(making calls: [BoardCall], on board: String, now: Date = .now) throws {
        try self.init(makeBoardCalls(board: board, calls: calls, now: now.timeIntervalSince1970 * 1000), now: now)
    }

    private init(_ change: BoardChange, now: Date) throws {
        loaded = LoadedBoard(
            json: change.board,
            board: try Wire.decode(BoardSnapshot.self, from: change.board),
            rails: try? RailGlance.of(board: change.board, now: now),
            scene: try Wire.decode(BoardScene.self, from: change.scene))
        calls = change.calls
        undo = change.undo
        made = change.made
    }
}

extension MachineConnection {
    /// Makes a change's calls on the machine, in order (MOB-228). It
    /// throws at the first the machine turns down.
    public func make(_ calls: [BoardCall]) async throws {
        for call in calls {
            _ = try await machine.call(name: call.name, args: call.args)
        }
    }
}
