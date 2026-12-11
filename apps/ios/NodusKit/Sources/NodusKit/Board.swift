import CoreGraphics
import Foundation

/// A project's board as the phone draws it (27 MOB-200…MOB-209), read from
/// its `board:load` answer in Rust by the Mac's own rules and geometry
/// (`board_scene`), so the app only draws what it's handed: everything on
/// it in the order the Mac paints it, in board units.
public struct BoardScene: Codable, Hashable, Sendable {
    /// What Fit shows (BOARD-032); none on a board with nothing on it.
    public var fit: BoardRect?
    /// The Mac's zoom range (MOB-201).
    public var minZoom: Double
    public var maxZoom: Double
    /// In the order they're drawn: frames, rails, cards and the rest, notes,
    /// links, then ink.
    public var items: [BoardItem]
}

/// A box in board units.
public struct BoardRect: Codable, Hashable, Sendable {
    public var x: Double
    public var y: Double
    public var w: Double
    public var h: Double

    public init(x: Double, y: Double, w: Double, h: Double) {
        self.x = x
        self.y = y
        self.w = w
        self.h = h
    }

    public var cgRect: CGRect { CGRect(x: x, y: y, width: w, height: h) }
}

/// A point in board units, `[x, y]`.
public typealias BoardSpot = [Double]

extension Array where Element == Double {
    /// A `[x, y]` point as a `CGPoint`.
    public var point: CGPoint { CGPoint(x: self[safe: 0] ?? 0, y: self[safe: 1] ?? 0) }
}

extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}

/// One thing on the board, by its `kind`. A kind this version doesn't know
/// is kept by its name, and not drawn.
public enum BoardItem: Codable, Hashable, Sendable, Identifiable {
    case frame(BoardFrame)
    case rail(BoardLane)
    case card(BoardCard)
    case view(BoardViewTile)
    case tile(BoardTile)
    case ticket(BoardChip)
    case shape(BoardShape)
    case note(BoardNote)
    case link(BoardLink)
    case ink(BoardInk)
    case other(String)

    public var id: String {
        switch self {
        case .frame(let it): "frame-\(it.id)"
        case .rail(let it): "rail-\(it.id)"
        case .card(let it): "card-\(it.id)"
        case .view(let it): "view-\(it.id)"
        case .tile(let it): "tile-\(it.id)"
        case .ticket(let it): "ticket-\(it.id)"
        case .shape(let it): "shape-\(it.id)"
        case .note(let it): "note-\(it.id)"
        case .link(let it): "link-\(it.id)"
        case .ink(let it): "ink-\(it.id)"
        case .other(let kind): "other-\(kind)"
        }
    }

    private enum Kind: String, CodingKey {
        case kind
    }

    public init(from decoder: any Decoder) throws {
        let kind = try decoder.container(keyedBy: Kind.self).decode(String.self, forKey: .kind)
        switch kind {
        case "frame": self = .frame(try BoardFrame(from: decoder))
        case "rail": self = .rail(try BoardLane(from: decoder))
        case "card": self = .card(try BoardCard(from: decoder))
        case "view": self = .view(try BoardViewTile(from: decoder))
        case "tile": self = .tile(try BoardTile(from: decoder))
        case "ticket": self = .ticket(try BoardChip(from: decoder))
        case "shape": self = .shape(try BoardShape(from: decoder))
        case "note": self = .note(try BoardNote(from: decoder))
        case "link": self = .link(try BoardLink(from: decoder))
        case "ink": self = .ink(try BoardInk(from: decoder))
        default: self = .other(kind)
        }
    }

    public func encode(to encoder: any Encoder) throws {
        let kind: String
        switch self {
        case .frame(let it): kind = "frame"; try it.encode(to: encoder)
        case .rail(let it): kind = "rail"; try it.encode(to: encoder)
        case .card(let it): kind = "card"; try it.encode(to: encoder)
        case .view(let it): kind = "view"; try it.encode(to: encoder)
        case .tile(let it): kind = "tile"; try it.encode(to: encoder)
        case .ticket(let it): kind = "ticket"; try it.encode(to: encoder)
        case .shape(let it): kind = "shape"; try it.encode(to: encoder)
        case .note(let it): kind = "note"; try it.encode(to: encoder)
        case .link(let it): kind = "link"; try it.encode(to: encoder)
        case .ink(let it): kind = "ink"; try it.encode(to: encoder)
        case .other(let name): kind = name
        }
        var fields = encoder.container(keyedBy: Kind.self)
        try fields.encode(kind, forKey: .kind)
    }

    /// Its box, for what a tap lands on and what's on screen; none for a
    /// link or ink.
    public var rect: BoardRect? {
        switch self {
        case .frame(let it): it.rect
        case .rail(let it): it.rect
        case .card(let it): it.rect
        case .view(let it): it.rect
        case .tile(let it): it.rect
        case .ticket(let it): it.rect
        case .shape(let it): it.rect
        case .note(let it): it.rect
        case .link, .ink, .other: nil
        }
    }
}

/// A frame (FRAME-001): its name in its header, how many things are in it,
/// and whether a card in it waits or works (BOARD-083).
public struct BoardFrame: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    public var name: String
    public var color: FolderColor
    public var status: SessionStatus?
    public var count: Int
}

/// A rail as a lane (RAIL-020…RAIL-048): its name, its tickets' chips where
/// the Mac's diagram puts them, the places of those that moved on, the
/// needs' arrows, and its footer, in the Rails tab's words (MOB-180).
public struct BoardLane: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    public var name: String
    public var counts: [RailCount]
    public var footer: RailFooter?
    public var chips: [BoardChip]
    public var places: [BoardPlace]
    public var arrows: [BoardArrow]
}

/// A ticket's chip (RAIL-044), on a rail or loose (TICKET-030).
public struct BoardChip: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    /// `T-4`.
    public var label: String
    public var title: String
    public var status: TicketStatus
    /// What it's doing, as its card on the Mac says it (TICKET-020).
    public var state: String
    public var needsYou: Bool?
    /// The session a tap opens (MOB-207); none before it starts.
    public var sessionId: String?
}

/// Where a ticket that moved on was (RAIL-048).
public struct BoardPlace: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    public var label: String
}

/// A need's arrow on a rail (RAIL-047): its line, its filled head, dashed
/// when the rail's brain set it.
public struct BoardArrow: Codable, Hashable, Sendable {
    public var line: [BoardSpot]
    public var head: [BoardSpot]
    public var brain: Bool
    public var width: Double
}

/// A session's card (CARD-001): its status dot, title and preview (CARD-026).
public struct BoardCard: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    public var title: String
    public var preview: String
    /// `reply`, `prompt` (in italics), `empty` (quiet) or `path` (a
    /// terminal's folder, in mono).
    public var previewKind: String
    public var status: SessionStatus
    public var live: Bool
    public var terminal: Bool
    public var expanded: Bool
    /// The board's coordinator (COORD-004).
    public var coordinator: Bool?
}

/// A view's tile (MOB-202): its title and its brain's status. A tap opens
/// its page full screen (MOB-142).
public struct BoardViewTile: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    public var title: String
    public var sessionId: String?
    public var status: SessionStatus?
}

/// MOB-203: a doc, goal, scheduled action or consultant, as a plain tile.
public struct BoardTile: Codable, Hashable, Sendable {
    public var id: String
    /// `doc`, `goal`, `schedule` or `consultant`.
    public var tile: String
    public var rect: BoardRect
    public var title: String
    public var detail: String?
    /// The session a goal's tile opens.
    public var sessionId: String?
}

/// A shape (spec 14), or a picture (`image`, `GET /api/files/<image>`).
public struct BoardShape: Codable, Hashable, Sendable {
    public var id: String
    /// `rect`, `ellipse`, `diamond`, `cylinder`, `parallelogram`,
    /// `hexagon`, `text` or `image`.
    public var shape: String
    public var rect: BoardRect
    public var color: InkColor
    public var text: String
    /// `soft` or `none`.
    public var fill: String
    /// `solid`, `dashed` or `none`.
    public var edge: String
    /// `s`, `m` or `l`.
    public var textSize: String
    public var bold: Bool
    public var outline: [BoardSpot]
    /// A cylinder's lid's front.
    public var lid: [BoardSpot]?
    /// Where its words go.
    public var words: BoardRect
    public var image: String?
}

/// A sticky note, or a sticker on its session's card (NOTEUI-033).
public struct BoardNote: Codable, Hashable, Sendable {
    public var id: String
    public var rect: BoardRect
    public var color: FolderColor
    public var text: String
    public var byClaude: Bool?
    public var sticker: Bool?
}

/// A link (LINK-001): the line it's stroked along, its ends' marks and its
/// labels' middles.
public struct BoardLink: Codable, Hashable, Sendable {
    public var id: String
    public var color: InkColor
    public var dashed: Bool
    public var width: Double
    public var line: [BoardSpot]
    public var heads: [BoardHead]
    public var labels: [BoardLabel]
}

/// A link's end: `arrow` (filled), `open` and `bar` (stroked `width`
/// thick), or `dot` (filled, radius `r`).
public struct BoardHead: Codable, Hashable, Sendable {
    public var mark: String
    public var points: [BoardSpot]
    public var r: Double?
    public var width: Double?
}

public struct BoardLabel: Codable, Hashable, Sendable {
    public var text: String
    public var at: BoardSpot
}

/// An ink mark: its path, or a label's words at its top-left.
public struct BoardInk: Codable, Hashable, Sendable {
    public var id: String
    /// `pen`, `arrow`, `rect` or `text`.
    public var ink: String
    public var color: InkColor
    public var width: Double
    public var path: [BoardStep]
    public var text: String?
    public var at: BoardSpot?
    public var font: Double?
    public var lineHeight: Double?
}

/// One step of a path: `move`, `line`, or `quad` with its `control`.
public struct BoardStep: Codable, Hashable, Sendable {
    public var op: String
    public var to: BoardSpot
    public var control: BoardSpot?
}

/// Ink's, shapes' and links' colours. Graphite is dark on the light board
/// and light on the dark one.
public struct InkColor: OpenString {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }

    public static let graphite: Self = "graphite"
    public static let red: Self = "red"
    public static let orange: Self = "orange"
    public static let green: Self = "green"
    public static let blue: Self = "blue"
    public static let purple: Self = "purple"

    /// `InkColor::ALL`'s order, which the Mac's shape colours follow.
    public static let all: [Self] = [.graphite, .red, .orange, .green, .blue, .purple]
}

/// Someone else on a server's board (SRV-180, MOB-205): one of a member's
/// devices, with their colour, and their pointer when it's on the board.
public struct PresencePeer: Codable, Hashable, Sendable, Identifiable {
    public var id: String { device }
    public var login: String
    public var device: String
    /// `#rrggbb`, worked out from the login.
    public var color: String
    public var cursor: PresenceCursor?
}

public struct PresenceCursor: Codable, Hashable, Sendable {
    public var x: Double
    public var y: Double
}

extension BoardScene {
    /// The board of a `board:load` answer as JSON, as the phone draws it.
    /// `now` says what a rail's tickets are doing.
    public static func of(board: String, now: Date = .now) throws -> BoardScene {
        try Wire.decode(BoardScene.self, from: boardScene(board: board, now: now.timeIntervalSince1970 * 1000))
    }

    /// A card's status, as a `status` event says it changed (MOB-208).
    public mutating func set(status: SessionStatus, live: Bool, of session: String) {
        for i in items.indices {
            guard case .card(var card) = items[i], card.id == session else { continue }
            card.status = status
            card.live = live
            items[i] = .card(card)
        }
    }

    /// The viewport that fits `fit` in a view `size` big, as the Mac's Zoom
    /// to fit does (MOB-201): none on an empty board.
    public func fitted(in size: CGSize) -> BoardViewport? {
        guard let fit, size.width > 0, size.height > 0 else { return nil }
        return fitBoard(
            x: fit.x, y: fit.y, w: fit.w, h: fit.h, width: Double(size.width), height: Double(size.height))
    }
}

extension MachineConnection {
    /// MOB-206: tells a server this phone has `project`'s board open,
    /// looking at `viewport`, with no pointer; none takes it off every
    /// board. False while it isn't connected.
    @discardableResult
    public func presence(project: String?, viewport: BoardViewport?) -> Bool {
        machine.presence(project: project, viewport: viewport)
    }
}
