import XCTest

/// Changing a board on an iPad (27 MOB-220…MOB-235), by finger, on Shop's
/// board in the fixtures, each on a spare fake machine of its own: what the
/// finger does shows at once, and the machine has the board's own calls
/// for it (MOB-228), which the fake machine keeps and announces as a
/// machine does (MOB-197).
final class BoardEditUITests: XCTestCase {
    private let view = "board-view-9b0c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"

    /// MOB-221, MOB-222: a tap selects a note, with its handles and dots; a
    /// drag moves it, as a `board:save-note`; a tap on empty board clears
    /// the selection.
    @MainActor
    func testATapSelectsAndADragMoves() throws {
        let (app, spare) = try openShop()
        let note = element("board-note-n-coupons", in: app)
        Board.middle(note).tap()
        XCTAssertTrue(element("board-handle-bottomRight", in: app).waitForExistence(timeout: 5), "no handles")
        XCTAssertTrue(element("board-dot-left", in: app).exists, "no edge dots")
        XCTAssertTrue(note.isSelected)

        let was = note.frame
        let zoom = was.width / 216
        Board.drag(from: spot(note, in: app), to: spot(note, in: app).withOffset(CGVector(dx: 90, dy: 40)))
        let moved = try call("board:save-note", on: spare) { args in (args["note"] as? [String: Any])?["id"] as? String == "n-coupons" }
        let saved = try XCTUnwrap(moved["note"] as? [String: Any])
        XCTAssertEqual(try XCTUnwrap(saved["x"] as? Double), 680 + 90 / zoom, accuracy: 4)
        XCTAssertEqual(try XCTUnwrap(saved["y"] as? Double), 40 / zoom, accuracy: 4)
        XCTAssertEqual(saved["text"] as? String, "Ask Sam about the coupon rules before Friday.")
        XCTAssertTrue(Board.waitUntil { abs(note.frame.minX - (was.minX + 90)) < 4 }, "the note didn't move: \(note.frame)")

        tap(emptySpot(app), in: app)
        XCTAssertTrue(Board.waitUntil { !self.element("board-handle-bottomRight", in: app).exists }, "still selected")
        XCTAssertEqual(changes(on: spare).count, 1, "\(changes(on: spare))")
    }

    /// MOB-223: a selected note's corner handle resizes it, the opposite
    /// corner kept.
    @MainActor
    func testAHandleResizes() throws {
        let (app, spare) = try openShop()
        let note = element("board-note-n-coupons", in: app)
        Board.middle(note).tap()
        let handle = element("board-handle-bottomRight", in: app)
        XCTAssertTrue(handle.waitForExistence(timeout: 5), "no handles")
        let zoom = note.frame.width / 216
        Board.drag(from: spot(handle, in: app), to: spot(handle, in: app).withOffset(CGVector(dx: 60, dy: 45)))
        let resized = try call("board:save-note", on: spare)
        let saved = try XCTUnwrap(resized["note"] as? [String: Any])
        XCTAssertEqual(try XCTUnwrap(saved["w"] as? Double), 216 + 60 / zoom, accuracy: 4)
        XCTAssertEqual(try XCTUnwrap(saved["h"] as? Double), 216 + 45 / zoom, accuracy: 4)
        XCTAssertEqual(saved["x"] as? Double, 680)
        XCTAssertEqual(saved["y"] as? Double, 0)
        XCTAssertTrue(Board.waitUntil { note.frame.width > 216 * zoom + 40 }, "the note didn't grow")
    }

    /// MOB-224: a long-press opens a menu of what can be done there.
    /// Delete takes a note, and its link with it; `Link from here` links a
    /// card to the next card tapped; `Open` opens a card's chat.
    @MainActor
    func testALongPressDeletesLinksAndOpens() throws {
        let (app, spare) = try openShop()
        let note = element("board-note-n-coupons", in: app)
        XCTAssertTrue(element("board-link-l-5", in: app).exists, "no link from the note")
        Board.middle(note).press(forDuration: 1)
        let delete = element("board-menu-delete", in: app)
        XCTAssertTrue(delete.waitForExistence(timeout: 5), "no menu")
        XCTAssertTrue(element("board-menu-link", in: app).exists)
        XCTAssertFalse(element("board-menu-open", in: app).exists, "a note doesn't open")
        delete.tap()
        let removed = try call("board:remove-notes", on: spare)
        XCTAssertEqual(removed["noteIds"] as? [String], ["n-coupons"])
        XCTAssertTrue(Board.waitUntil { !note.exists }, "the note is still there")
        XCTAssertFalse(element("board-link-l-5", in: app).exists, "its link stayed")

        Board.middle(element("board-card-s-3", in: app)).press(forDuration: 1)
        let link = element("board-menu-link", in: app)
        XCTAssertTrue(link.waitForExistence(timeout: 5), "no menu")
        XCTAssertEqual(element("board-menu-delete", in: app).label, "Archive")
        link.tap()
        XCTAssertTrue(element("board-linking", in: app).waitForExistence(timeout: 5), "no word to tap the other end")
        tap(Board.middle(element("board-card-s-7", in: app)), in: app)
        let linked = try call("board:save-links", on: spare)
        let made = try XCTUnwrap((linked["links"] as? [[String: Any]])?.first)
        XCTAssertEqual((made["from"] as? [String: Any])?["node"] as? String, "s-3")
        XCTAssertEqual((made["to"] as? [String: Any])?["node"] as? String, "s-7")
        let id = try XCTUnwrap(made["id"] as? String)
        XCTAssertTrue(element("board-link-\(id)", in: app).waitForExistence(timeout: 5), "the link isn't drawn")

        Board.middle(element("board-card-s-1", in: app)).press(forDuration: 1)
        let open = element("board-menu-open", in: app)
        XCTAssertTrue(open.waitForExistence(timeout: 5), "no menu")
        open.tap()
        let title = element("chat-title", in: app)
        XCTAssertTrue(title.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(title.label.hasPrefix("Fix the checkout total"), title.label)
    }

    /// MOB-225: a selected view's edge dot drags out a link to what it's
    /// let go on; let go on empty board, it makes none.
    @MainActor
    func testAnEdgeDotDrawsALink() throws {
        let (app, spare) = try openShop()
        let tile = element(view, in: app)
        Board.middle(tile).tap()
        let dot = element("board-dot-top", in: app)
        XCTAssertTrue(dot.waitForExistence(timeout: 5), "no edge dots")
        Board.drag(from: spot(dot, in: app), to: emptySpot(app))
        Thread.sleep(forTimeInterval: 1)
        XCTAssertTrue(changes(on: spare).isEmpty, "a link to nothing: \(changes(on: spare))")

        Board.drag(from: spot(dot, in: app), to: spot(element("board-note-n-coupons", in: app), in: app))
        let linked = try call("board:save-links", on: spare)
        let made = try XCTUnwrap((linked["links"] as? [[String: Any]])?.first)
        XCTAssertEqual((made["from"] as? [String: Any])?["node"] as? String, "9b0c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e")
        XCTAssertEqual((made["to"] as? [String: Any])?["node"] as? String, "n-coupons")
        XCTAssertEqual(made["color"] as? String, "graphite")
        let id = try XCTUnwrap(made["id"] as? String)
        XCTAssertTrue(element("board-link-\(id)", in: app).waitForExistence(timeout: 5), "the link isn't drawn")
    }

    /// MOB-226, MOB-227: `Note` puts a yellow note where the finger taps,
    /// open for words; a shape from `Shape` goes where the next tap is, and
    /// a double-tap types into it again.
    @MainActor
    func testTheToolbarAddsNotesAndShapes() throws {
        let (app, spare) = try openShop()
        element("board-tool-note", in: app).tap()
        let spot = emptySpot(app)
        tap(spot, in: app)
        let added = try call("board:save-note", on: spare)
        let note = try XCTUnwrap(added["note"] as? [String: Any])
        XCTAssertEqual(note["color"] as? String, "yellow")
        XCTAssertEqual(note["text"] as? String, "")
        let id = try XCTUnwrap(note["id"] as? String)
        let drawn = element("board-note-\(id)", in: app)
        XCTAssertTrue(drawn.waitForExistence(timeout: 5), "the note isn't drawn")
        XCTAssertEqual(drawn.frame.midX, spot.screenPoint.x, accuracy: 3, "not where the finger was")
        type("Ship", in: app)
        let words = try call("board:save-note", on: spare, after: 1)
        XCTAssertEqual((words["note"] as? [String: Any])?["text"] as? String, "Ship")
        XCTAssertTrue(Board.waitUntil { drawn.label == "Ship" }, "the note says \(drawn.label)")

        element("board-tool-shape", in: app).tap()
        let diamond = app.buttons["Diamond"]
        XCTAssertTrue(diamond.waitForExistence(timeout: 5), "no shapes")
        diamond.tap()
        tap(spot.withOffset(CGVector(dx: 0, dy: 180)), in: app)
        let shaped = try call("board:save-shapes", on: spare)
        let shape = try XCTUnwrap((shaped["shapes"] as? [[String: Any]])?.first)
        XCTAssertEqual(shape["kind"] as? String, "diamond")
        XCTAssertEqual(shape["color"] as? String, "graphite")
        let shapeId = try XCTUnwrap(shape["id"] as? String)
        let cancel = element("board-typing-cancel", in: app)
        XCTAssertTrue(cancel.waitForExistence(timeout: 5), "not open for words")
        cancel.tap()
        Board.middle(element("board-shape-\(shapeId)", in: app)).doubleTap()
        type("Paid", in: app)
        let named = try call("board:save-shapes", on: spare, after: 1)
        XCTAssertEqual((named["shapes"] as? [[String: Any]])?.first?["text"] as? String, "Paid")
    }

    /// MOB-235: an iPhone's board doesn't change; nor does an iPad's while
    /// its machine is away.
    @MainActor
    func testABoardChangesOnlyOnAnIPadWithItsMachine() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try Board.openShop(on: spare, look: .light)
        let toolbar = element("board-tool-pointer", in: app)
        guard Columns.iPad else {
            XCTAssertFalse(toolbar.exists, "a toolbar on an iPhone")
            return
        }
        XCTAssertTrue(toolbar.waitForExistence(timeout: 5), "no toolbar")
        try FakeMachine.stop(spare)
        XCTAssertTrue(Board.waitUntil(timeout: 30) { !toolbar.exists }, "a toolbar while its machine is away")
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        Board.element(id, in: app)
    }
}
