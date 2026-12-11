import XCTest

/// Undo on an iPad's board (27 MOB-233): the iPad's own changes, last
/// first, each with the calls that put things as they were.
final class BoardUndoUITests: XCTestCase {
    /// MOB-233: Undo takes back the iPad's own last change, then the one
    /// before: a delete comes back with its link, a move goes back.
    @MainActor
    func testUndoTakesBackTheLastChange() throws {
        let (app, spare) = try openShop()
        let note = element("board-note-n-coupons", in: app)
        let undo = element("board-undo", in: app)
        XCTAssertFalse(undo.isEnabled, "nothing to undo yet")
        let was = note.frame
        Board.middle(note).tap()
        Board.drag(from: spot(note, in: app), to: spot(note, in: app).withOffset(CGVector(dx: 0, dy: 90)))
        _ = try call("board:save-note", on: spare)
        Board.middle(note).press(forDuration: 1)
        let delete = element("board-menu-delete", in: app)
        XCTAssertTrue(delete.waitForExistence(timeout: 5), "no menu")
        delete.tap()
        _ = try call("board:remove-notes", on: spare)
        XCTAssertTrue(Board.waitUntil { !note.exists }, "the note is still there")

        XCTAssertTrue(Board.waitUntil { undo.isEnabled }, "Undo is off")
        undo.tap()
        let back = try call("board:save-note", on: spare, after: 1)
        XCTAssertEqual((back["note"] as? [String: Any])?["id"] as? String, "n-coupons")
        let relinked = try call("board:save-links", on: spare)
        XCTAssertEqual((relinked["links"] as? [[String: Any]])?.first?["id"] as? String, "l-5")
        XCTAssertTrue(note.waitForExistence(timeout: 5), "the note didn't come back")
        XCTAssertTrue(element("board-link-l-5", in: app).waitForExistence(timeout: 5), "its link didn't come back")
        XCTAssertGreaterThan(note.frame.minY, was.minY + 60, "it came back where it was moved to")

        undo.tap()
        let unmoved = try call("board:save-note", on: spare, after: 2)
        let saved = try XCTUnwrap(unmoved["note"] as? [String: Any])
        XCTAssertEqual(saved["x"] as? Double, 680)
        XCTAssertEqual(saved["y"] as? Double, 0)
        XCTAssertTrue(Board.waitUntil { abs(note.frame.minY - was.minY) < 2 }, "the note didn't go back: \(note.frame)")
        XCTAssertTrue(Board.waitUntil { !undo.isEnabled }, "more to undo")
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        Board.element(id, in: app)
    }
}
