import Foundation
import NodusKit
import PencilKit
import Testing

@testable import Nodus

/// Ink from an iPad (27 MOB-229…MOB-232): a stroke PencilKit recorded,
/// from a finger with `Pen` picked or from Pencil at any time, becomes the
/// board's own ink, as the Mac's pen keeps it, and goes by itself with
/// `board:add-ink`. A simulator can't be given a Pencil, so the strokes
/// here are made as PencilKit records each.
@Suite("Ink from a finger and from Pencil")
struct InkTests {
    /// A board with nothing on it, as `board:load` answers.
    private let board = """
        {"project": {"id": "p-shop", "name": "Shop", "repoPath": "/Users/example/shop", "color": "orange",
         "createdAt": 0}, "cards": [], "archive": {"x": -400, "y": 0, "w": 344, "h": 340}, "sections": [],
         "notes": [], "views": [], "ink": []}
        """

    /// Where the board is on screen: board point (x, y) shows at
    /// (x × 0.5 + 100, y × 0.5 + 50).
    private let viewport = BoardViewport(x: 100, y: 50, zoom: 0.5)

    /// An L on screen: 200 right from (200, 150), then 100 down, a control
    /// point every 20 points, as PencilKit records a stroke.
    private let line: [CGPoint] =
        stride(from: 200, through: 400, by: 20).map { CGPoint(x: $0, y: 150) }
        + stride(from: 170, through: 250, by: 20).map { CGPoint(x: 400, y: $0) }

    /// A finger's stroke: the same force all the way, upright. Pencil's:
    /// pressing harder and tilting as it goes, so PencilKit's own width
    /// changes along it.
    private func stroke(byPencil: Bool) -> PKStroke {
        let points = line.enumerated().map { i, at in
            let along = Double(i) / Double(line.count - 1)
            return PKStrokePoint(
                location: at, timeOffset: Double(i) * 0.016,
                size: CGSize(width: byPencil ? 2 + 4 * along : 3, height: byPencil ? 2 + 4 * along : 3),
                opacity: 1, force: byPencil ? 0.2 + along : 1, azimuth: byPencil ? along : 0,
                altitude: byPencil ? .pi / 2 - along / 2 : .pi / 2)
        }
        return PKStroke(ink: PKInk(.monoline, color: .systemBlue), path: PKStrokePath(controlPoints: points, creationDate: .now))
    }

    /// The `board:add-ink` a stroke makes, its one stroke as JSON.
    private func ink(_ stroke: PKStroke) throws -> (call: BoardCall, stroke: [String: Any]) {
        let points = InkCapture.points(of: stroke, viewport: viewport)
        let changed = try ChangedBoard(.ink(points: points, color: .blue, zoom: viewport.zoom), on: board)
        let call = try #require(changed.calls.first)
        let args = try #require(JSONSerialization.jsonObject(with: Data(call.args.utf8)) as? [String: Any])
        let strokes = try #require(args["strokes"] as? [[String: Any]])
        #expect(changed.calls.count == 1 && strokes.count == 1, "one stroke, by itself")
        #expect(args["projectId"] as? String == "p-shop")
        return (call, try #require(strokes.first))
    }

    /// The board's ink: a pen stroke in the colour picked, as thick as the
    /// pen is on screen at the zoom (size 2 at half size), its points in
    /// board units along the L, simplified to its ends and its corner and
    /// rounded to a tenth, as the Mac's pen keeps them.
    private func expectBoardsInk(_ made: (call: BoardCall, stroke: [String: Any])) throws {
        #expect(made.call.name == "board:add-ink")
        let stroke = made.stroke
        #expect(Set(stroke.keys) == ["id", "kind", "color", "points", "size"])
        #expect(stroke["kind"] as? String == "pen")
        #expect(stroke["color"] as? String == "blue")
        #expect(stroke["size"] as? Double == 2)
        let points = try #require(stroke["points"] as? [Double])
        #expect(points.allSatisfy { ($0 * 10).rounded() == $0 * 10 }, "rounded to a tenth: \(points)")
        let corners = stride(from: 0, to: points.count, by: 2).map { CGPoint(x: points[$0], y: points[$0 + 1]) }
        // (200, 150) on screen is (200, 200) on the board, (400, 150) is
        // (600, 200), (400, 250) is (600, 400).
        let first = try #require(corners.first)
        let last = try #require(corners.last)
        #expect(abs(first.x - 200) <= 4 && abs(first.y - 200) <= 1, "starts at \(first)")
        #expect(abs(last.x - 600) <= 1 && abs(last.y - 400) <= 4, "ends at \(last)")
        #expect(corners.contains { abs($0.x - 600) <= 8 && abs($0.y - 200) <= 8 }, "turns at the corner: \(corners)")
        // PencilKit rounds the corner; Douglas-Peucker keeps a few points
        // round it, of the two hundred taken.
        #expect(corners.count <= 10, "simplified: \(corners)")
    }

    @Test("A finger's stroke, with Pen picked, is the board's ink (MOB-229, MOB-232)")
    func aFingersStroke() throws {
        try expectBoardsInk(ink(stroke(byPencil: false)))
    }

    @Test("Pencil's stroke is the same ink, one width whatever the pressure (MOB-230, MOB-232)")
    func aPencilsStroke() throws {
        let pencil = try ink(stroke(byPencil: true))
        try expectBoardsInk(pencil)
        var finger = try ink(stroke(byPencil: false)).stroke
        var byPencil = pencil.stroke
        finger["id"] = nil
        byPencil["id"] = nil
        #expect(NSDictionary(dictionary: finger) == NSDictionary(dictionary: byPencil))
    }

    @Test("The pen draws on screen as thick as the stroke will be on the board")
    func thePensWidth() {
        #expect(InkCapture.screenWidth(zoom: 1) == 3)
        #expect(InkCapture.screenWidth(zoom: 0.5) == 3)
        // Past the Mac's range of sizes, it's thinner or thicker on screen.
        #expect(abs(InkCapture.screenWidth(zoom: 0.1) - 1.2) < 1e-9)
        #expect(InkCapture.screenWidth(zoom: 4) == 6)
    }
}
