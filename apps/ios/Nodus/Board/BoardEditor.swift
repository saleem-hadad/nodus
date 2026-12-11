import NodusKit
import SwiftUI

/// What the iPad's toolbar, fingers and Pencil are doing on a board (27
/// MOB-220…MOB-233): the tool picked, what's selected, the long-press menu,
/// a link waiting for its end, words being typed, and the board as it
/// shows while a finger moves something.
@MainActor @Observable
final class BoardEditor {
    /// MOB-226: the toolbar's tools.
    enum Tool: Hashable {
        case pointer
        case note
        /// A shape of this kind (spec 14's bodies, or words).
        case shape(String)
        case pen
    }

    var tool: Tool = .pointer
    /// The pen's colour, one of the Mac's ink colours, red as the Mac's pen
    /// starts (MOB-232).
    var inkColor: InkColor = .red
    /// Pencil's double-tap or squeeze turned the eraser on (MOB-231).
    var erasing = false
    /// What a tap picked (MOB-221), by its id on the board.
    var selected: String?
    /// The long-press menu, and where on the board's view it opened
    /// (MOB-224).
    var menu: (thing: BoardThing, at: CGPoint)?
    /// `Link from here`: the link waits for the next thing tapped (MOB-225).
    var linkingFrom: String?
    /// A note's or shape's words being typed (MOB-227).
    var typing: (id: String, text: String)?
    /// The board as it shows while a finger moves or resizes something.
    var preview: BoardScene?
    /// A link being dragged out of an edge dot, on screen.
    var linkLine: (from: CGPoint, to: CGPoint)?
    /// The eraser's path, on screen, while it erases.
    var trail: [CGPoint] = []
    /// What a finger is dragging.
    var dragging: Dragging?
    /// Why the last change didn't go, for a moment.
    var problem: String?

    enum Dragging {
        case pan(BoardViewport)
        /// The eraser, under a finger, with `Pen` picked (MOB-231).
        case erase
        case move(String)
        case resize(String, BoardCorner)
        case link(String)
    }

    /// Shown for a few seconds.
    func say(_ problem: String) {
        self.problem = problem
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(4))
            if self?.problem == problem {
                self?.problem = nil
            }
        }
    }
}

/// One thing on the board as a finger takes it, with what can be done to
/// it on an iPad (MOB-221…MOB-225, MOB-234).
struct BoardThing: Equatable {
    enum Kind: Equatable {
        case card(terminal: Bool, expanded: Bool, live: Bool)
        case view
        case tile(session: Bool)
        case ticket
        case note
        case shape
        case picture
        case frame
        case rail
        case link
        case ink
    }

    let kind: Kind
    let id: String
    /// Its box on the board; none for a link or ink.
    let rect: CGRect?
    /// What a tap on it opens (MOB-207).
    let opens: Opens?

    enum Opens: Equatable {
        case chat(String)
        case page(BoardViewTile)
        case ticket(BoardChip)
    }

    /// A finger drags it (MOB-222).
    var moves: Bool {
        switch kind {
        case .card, .view, .note, .shape, .picture, .frame: true
        default: false
        }
    }

    /// It has corner handles once selected (MOB-223).
    var resizes: Bool {
        switch kind {
        case .card(_, let expanded, _): expanded
        case .view, .note, .shape, .picture, .frame: true
        default: false
        }
    }

    /// It has edge dots once selected, and holds a link's end (MOB-225).
    var links: Bool {
        switch kind {
        case .card, .view, .note, .shape, .picture: true
        default: false
        }
    }

    /// Its menu has Delete (MOB-224): a card is archived; a terminal, a
    /// view, a tile or a ticket isn't deleted here.
    var deletes: Bool {
        switch kind {
        case .card(let terminal, _, _): !terminal
        case .note, .shape, .picture, .frame, .link, .ink: true
        default: false
        }
    }

    /// Words go in it (MOB-227).
    var types: Bool {
        kind == .note || kind == .shape
    }
}

extension BoardScene {
    /// What a finger at board point `p` takes (MOB-221): the topmost thing
    /// drawn there, a frame by its header, a rail's ticket by its chip. A
    /// sticker rides on its card, and a link or ink is left to a long-press.
    func thing(at p: CGPoint) -> BoardThing? {
        for item in items.reversed() {
            switch item {
            case .rail(let lane):
                guard lane.rect.cgRect.contains(p) else { continue }
                if let chip = lane.chips.first(where: { $0.rect.cgRect.contains(p) }) {
                    return BoardThing(.ticket(chip))
                }
            case .frame(let frame):
                var header = frame.rect.cgRect
                header.size.height = min(44, header.height)
                if header.contains(p) {
                    return BoardThing(item)
                }
            case .note(let note) where note.sticker == true:
                continue
            case .link, .ink, .other:
                continue
            default:
                if let rect = item.rect, rect.cgRect.contains(p) {
                    return BoardThing(item)
                }
            }
        }
        return nil
    }

    /// What a long-press at `p` takes (MOB-224): ink or a link within
    /// `reach` board units of it first, as they're drawn over the rest, then
    /// what a tap would take.
    func anything(at p: CGPoint, reach: Double) -> BoardThing? {
        for item in items.reversed() {
            switch item {
            case .ink(let ink) where ink.ink != "text":
                let line = ink.path.flatMap { step in [step.control?.point, step.to.point].compactMap { $0 } }
                if Self.near(p, line, within: reach + ink.width / 2) {
                    return BoardThing(item)
                }
            case .link(let link):
                if Self.near(p, link.line.map(\.point), within: reach + link.width / 2) {
                    return BoardThing(item)
                }
            default:
                continue
            }
        }
        return thing(at: p)
    }

    /// The thing with this id, as it's drawn now.
    func thing(id: String) -> BoardThing? {
        for item in items {
            if case .rail(let lane) = item, let chip = lane.chips.first(where: { $0.id == id }) {
                return BoardThing(.ticket(chip))
            }
            if item.selectionId == id || item.recordId == id {
                return BoardThing(item)
            }
        }
        return nil
    }

    private static func near(_ p: CGPoint, _ line: [CGPoint], within reach: Double) -> Bool {
        if line.count == 1, let only = line.first {
            return hypot(p.x - only.x, p.y - only.y) <= reach
        }
        return zip(line, line.dropFirst()).contains { a, b in
            let dx = b.x - a.x
            let dy = b.y - a.y
            let length = dx * dx + dy * dy
            let t = length == 0 ? 0 : max(0, min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / length))
            return hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy)) <= reach
        }
    }
}

extension BoardThing {
    init(_ item: BoardItem) {
        switch item {
        case .card(let card):
            self.init(
                kind: .card(terminal: card.terminal, expanded: card.expanded, live: card.live), id: card.id,
                rect: card.rect.cgRect, opens: .chat(card.id))
        case .view(let view):
            self.init(kind: .view, id: view.id, rect: view.rect.cgRect, opens: .page(view))
        case .tile(let tile):
            self.init(
                kind: .tile(session: tile.sessionId != nil), id: tile.id, rect: tile.rect.cgRect,
                opens: tile.sessionId.map(Opens.chat))
        case .ticket(let chip):
            self.init(kind: .ticket, id: chip.id, rect: chip.rect.cgRect, opens: .ticket(chip))
        case .note(let note):
            self.init(kind: .note, id: note.id, rect: note.rect.cgRect, opens: nil)
        case .shape(let shape):
            self.init(kind: shape.shape == "image" ? .picture : .shape, id: shape.id, rect: shape.rect.cgRect, opens: nil)
        case .frame(let frame):
            self.init(kind: .frame, id: frame.id, rect: frame.rect.cgRect, opens: nil)
        case .link(let link):
            self.init(kind: .link, id: link.id, rect: nil, opens: nil)
        case .ink(let ink):
            self.init(kind: .ink, id: ink.id, rect: nil, opens: nil)
        case .rail(let lane):
            self.init(kind: .rail, id: lane.id, rect: lane.rect.cgRect, opens: nil)
        case .other(let kind):
            self.init(kind: .link, id: kind, rect: nil, opens: nil)
        }
    }
}

extension BoardItem {
    /// Its record's id on the board, as a change names it.
    var recordId: String? {
        switch self {
        case .frame(let it): it.id
        case .rail(let it): it.id
        case .card(let it): it.id
        case .view(let it): it.id
        case .tile(let it): it.id
        case .ticket(let it): it.id
        case .shape(let it): it.id
        case .note(let it): it.id
        case .link(let it): it.id
        case .ink(let it): it.id
        case .other: nil
        }
    }
}
