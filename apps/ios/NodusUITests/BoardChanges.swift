import XCTest

/// Changing Shop's board on an iPad (27 S18), for `BoardEditUITests`,
/// `BoardInkUITests` and `BoardUndoUITests`: the board opened on a spare
/// machine of its own, with room round what's on it, spots to touch, words
/// to type, and the board's calls the fake machine had (MOB-197).
extension XCTestCase {
    /// Shop's board on a spare machine of its own, on an iPad, zoomed out a
    /// little; the spare's address.
    @MainActor
    func openShop(look: Look = .light) throws -> (XCUIApplication, String) {
        continueAfterFailure = false
        try XCTSkipUnless(Columns.iPad, "the board changes on an iPad")
        let spare = try FakeMachine.spare()
        let app = try Board.openShop(on: spare, look: look)
        XCTAssertTrue(Board.element("board-tool-pointer", in: app).waitForExistence(timeout: 10), "no toolbar")
        zoomOut(app)
        return (app, spare)
    }

    /// Fitted, then out a little, for room round what's on the board: in
    /// portrait the list sits beside it.
    @MainActor
    func zoomOut(_ app: XCUIApplication) {
        Board.fit(app)
        let card = Board.element("board-card-s-1", in: app)
        let was = card.frame.width
        // A pinch closing starts at the corners of what it's on: on the
        // whole board, one finger would come down on Fit.
        Board.element("board-rail-r-review", in: app).pinch(withScale: 0.7, velocity: -1)
        XCTAssertTrue(Board.waitUntil(timeout: 5) { card.frame.width < was * 0.85 }, "the pinch didn't zoom out")
        Thread.sleep(forTimeInterval: 0.5)
    }

    /// The middle of `thing` as it is now, on the screen: a drag from it
    /// isn't taken along as the thing moves.
    @MainActor
    func spot(_ thing: XCUIElement, in app: XCUIApplication) -> XCUICoordinate {
        let frame = thing.frame
        return app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: frame.midX, dy: frame.midY))
    }

    /// A spot on Shop's board with nothing on it: right of its view.
    @MainActor
    func emptySpot(_ app: XCUIApplication) -> XCUICoordinate {
        let board = Board.element("board", in: app).frame
        let tile = Board.element("board-view-9b0c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", in: app).frame
        let at = CGPoint(x: tile.maxX + 60, y: tile.midY)
        XCTAssertTrue(board.insetBy(dx: 20, dy: 20).contains(at), "\(at) is off the board, \(board)")
        return app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: at.x, dy: at.y))
    }

    @MainActor
    func tap(_ at: XCUICoordinate, in app: XCUIApplication) {
        at.tap()
        Thread.sleep(forTimeInterval: 0.3)
    }

    /// Words into the open note or shape, then Done (MOB-227).
    @MainActor
    func type(_ words: String, in app: XCUIApplication) {
        let field = Board.element("board-typing", in: app)
        XCTAssertTrue(field.waitForExistence(timeout: 5), "not open for words")
        if !Board.waitUntil(timeout: 3, { field.value(forKey: "hasKeyboardFocus") as? Bool ?? false }) {
            field.tap()
        }
        field.typeText(words)
        Board.element("board-typing-done", in: app).tap()
    }

    /// The board changes this machine had, in order: each `(call, args)`.
    func changes(on machine: String) -> [(call: String, args: [String: Any])] {
        let names = Set([
            "board:save-nodes", "board:save-note", "board:remove-notes", "board:save-shapes", "board:remove-shapes",
            "board:save-links", "board:remove-links", "board:save-section", "board:remove-section", "board:add-ink",
            "board:remove-ink", "views:save", "rails:change",
        ])
        return ((try? FakeMachine.calls(of: machine)) ?? []).compactMap { line in
            guard let call = line["call"] as? String, names.contains(call) else { return nil }
            return (call, line["args"] as? [String: Any] ?? [:])
        }
    }

    /// The arguments of the machine's call `name`, past the first `after`
    /// of them that `matches`, once it has had it.
    @MainActor
    func call(
        _ name: String, on machine: String, after: Int = 0, _ matches: ([String: Any]) -> Bool = { _ in true }
    ) throws -> [String: Any] {
        var found: [[String: Any]] = []
        _ = Board.waitUntil {
            found = changes(on: machine).filter { $0.call == name && matches($0.args) }.map(\.args)
            return found.count > after
        }
        guard found.count > after else {
            throw BoardCallMissing(call: name, had: changes(on: machine).map(\.call))
        }
        return found[after]
    }
}

struct BoardCallMissing: Error, CustomStringConvertible {
    let call: String
    let had: [String]
    var description: String { "No \(call); the machine had \(had)" }
}
