import XCTest

/// Ink on an iPad's board (27 MOB-229…MOB-232): with `Pen` picked a finger
/// draws, as Pencil does at any time, two fingers still zoom, and the
/// eraser takes whole strokes; screenshots of the pointer and the pen.
/// Pencil itself can't be driven in a simulator: NodusTests' `InkTests`
/// turns a Pencil stroke into the board's ink.
final class BoardInkUITests: XCTestCase {
    /// MOB-220, MOB-229, MOB-231, MOB-232: with `Pen` picked one finger
    /// draws, in the colour picked, as a `board:add-ink` of its own, while a
    /// pinch still zooms and draws nothing; `Pen` again is the eraser, which
    /// takes the stroke away.
    @MainActor
    func testAFingerDrawsWithThePenAndErases() throws {
        let (app, spare) = try openShop()
        let card = element("board-card-s-1", in: app)
        element("board-tool-pen", in: app).tap()
        element("board-ink-blue", in: app).tap()
        let from = emptySpot(app).withOffset(CGVector(dx: -60, dy: 0))
        Board.drag(from: from, to: from.withOffset(CGVector(dx: 120, dy: 50)))
        let drawn = try call("board:add-ink", on: spare)
        let stroke = try XCTUnwrap((drawn["strokes"] as? [[String: Any]])?.first)
        XCTAssertEqual(stroke["kind"] as? String, "pen")
        XCTAssertEqual(stroke["color"] as? String, "blue")
        let zoom = card.frame.width / 288
        XCTAssertEqual(try XCTUnwrap(stroke["size"] as? Double), min(max(1 / zoom, 0.5), 4), accuracy: 0.011)
        let points = try XCTUnwrap(stroke["points"] as? [Double])
        XCTAssertGreaterThanOrEqual(points.count, 4)
        XCTAssertEqual(points[points.count - 2] - points[0], 120 / zoom, accuracy: 8, "\(points)")

        // MOB-220: two fingers zoom, whatever the tool, and draw nothing.
        let was = card.frame.width
        element("board", in: app).pinch(withScale: 1.4, velocity: 1)
        XCTAssertTrue(Board.waitUntil { card.frame.width > was * 1.2 }, "the pinch didn't zoom")
        XCTAssertEqual(changes(on: spare).count, 1, "\(changes(on: spare))")

        // MOB-231: the eraser, across the stroke where it is now.
        zoomOut(app)
        element("board-tool-pen", in: app).tap()
        XCTAssertEqual(element("board-tool-pen", in: app).label, "Eraser")
        let across = emptySpot(app).withOffset(CGVector(dx: 0, dy: -60))
        Board.drag(from: across, to: across.withOffset(CGVector(dx: 0, dy: 140)))
        let erased = try call("board:remove-ink", on: spare)
        XCTAssertEqual(erased["ids"] as? [String], [try XCTUnwrap(stroke["id"] as? String)])
    }

    // Screenshots of the two modes, on an iPad.

    @MainActor func testPointerAndPenInLight() throws { try modes(.light) }
    @MainActor func testPointerAndPenInDark() throws { try modes(.dark) }

    /// Pointer: a note selected, its handles and dots, the toolbar. Pen: a
    /// stroke drawn in blue, with the colours beside the pen.
    @MainActor
    private func modes(_ look: Look) throws {
        let (app, spare) = try openShop(look: look)
        look.waitForIt(in: element("board", in: app))
        let note = element("board-note-n-coupons", in: app)
        Board.shots("board-edit-pointer", look: look, in: self) {
            Board.fit(app)
            if !element("board-handle-bottomRight", in: app).exists {
                Board.middle(note).tap()
            }
            XCTAssertTrue(element("board-handle-bottomRight", in: app).waitForExistence(timeout: 5), "no handles")
        }
        zoomOut(app)
        tap(emptySpot(app), in: app)
        element("board-tool-pen", in: app).tap()
        element("board-ink-blue", in: app).tap()
        let from = Board.middle(element("board-card-s-5", in: app)).withOffset(CGVector(dx: -60, dy: 0))
        Board.drag(from: from, to: from.withOffset(CGVector(dx: 140, dy: -30)))
        _ = try call("board:add-ink", on: spare)
        Board.shots("board-edit-pen", look: look, in: self) { Board.fit(app) }
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        Board.element(id, in: app)
    }
}
