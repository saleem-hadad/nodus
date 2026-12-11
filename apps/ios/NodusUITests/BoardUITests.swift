import XCTest

/// A project's board (27 MOB-200…MOB-209), on Shop's board in the fixtures:
/// the Checkout frame round two cards, a note, a sticker, a view, three
/// rails with their tickets, shapes linked in a small flow, a picture,
/// ink, a doc, a goal, a scheduled action and a loose ticket. Each test has
/// a spare fake machine of its own, since one changes the machine's state.
final class BoardUITests: XCTestCase {
    @MainActor func testShopsBoardInLight() throws { try shopsBoard(.light) }
    @MainActor func testShopsBoardInDark() throws { try shopsBoard(.dark) }

    /// MOB-200…MOB-202: it opens fitted to what's on it, and pinches closer
    /// and pans; screenshots at three zooms.
    @MainActor
    private func shopsBoard(_ look: Look) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try Board.openShop(on: spare, look: look)

        // Everything the phone draws is where the Mac has it.
        for id in [
            "board-frame-f-checkout", "board-card-s-1", "board-card-s-3", "board-card-s-5", "board-card-s-7",
            "board-note-n-coupons", "board-rail-r-build", "board-ticket-t-4", "board-ticket-t-8",
            "board-shape-sh-paid", "board-shape-sh-hero", "board-tile-g-fast", "board-tile-d-pricing",
            "board-view-9b0c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e",
        ] {
            XCTAssertTrue(element(id, in: app).exists, "no \(id)")
        }
        XCTAssertEqual(element("board-card-s-1", in: app).label, "Fix the checkout total, Needs you")
        XCTAssertEqual(element("board-rail-r-build", in: app).label, "Building, 2 waiting · 1 needs you · 3 moved on")
        XCTAssertTrue(element("board-ticket-t-4", in: app).label.hasPrefix("T-4 Add the CSV export, Needs you"))
        // Cards kept off the board aren't drawn: the rails' sessions and an
        // archived card (MOB-204).
        XCTAssertFalse(element("board-card-s-4", in: app).exists)
        XCTAssertFalse(element("board-card-s-8", in: app).exists)

        // MOB-201: fitted, everything's on the screen.
        let board = element("board", in: app)
        let fitted = element("board-card-s-1", in: app).frame
        XCTAssertTrue(board.frame.contains(fitted), "\(fitted) isn't on \(board.frame)")
        XCTAssertTrue(board.frame.contains(element("board-tile-a-report", in: app).frame))
        look.waitForIt(in: board)
        Board.shots("board-1-fit", look: look, in: self) { Board.fit(app) }
        // A drag brings the Checkout frame to the middle, and a pinch
        // there brings it closer, about the fingers.
        let checkout = element("board-frame-f-checkout", in: app)
        Board.shots("board-2-near", look: look, in: self) {
            Board.fit(app)
            Board.drag(checkout, to: board)
            board.pinch(withScale: 2, velocity: 2)
        }
        let near = element("board-card-s-1", in: app).frame
        XCTAssertGreaterThan(near.width, fitted.width * 1.5, "the pinch didn't zoom")
        XCTAssertTrue(board.frame.intersects(near), "the drag didn't bring the frame over")
        // Closer still: a card and the sticker on it.
        Board.shots("board-3-close", look: look, in: self) {
            Board.fit(app)
            Board.drag(checkout, to: board)
            board.pinch(withScale: 4, velocity: 2)
        }
        XCTAssertGreaterThan(element("board-card-s-1", in: app).frame.width, fitted.width * 2.5)
        // Fit shows everything again, at whatever size the columns left it.
        Board.fit(app)
        XCTAssertTrue(board.frame.contains(element("board-card-s-1", in: app).frame), "s-1 isn't on the board")
        XCTAssertTrue(board.frame.contains(element("board-tile-a-report", in: app).frame), "the tile isn't on it")
    }

    /// MOB-208: a board event loads the board again, and a card another
    /// device moved moves on the canvas: s-1 goes 380 left, out of its
    /// frame.
    @MainActor
    func testABoardEventMovesACard() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try Board.openShop(on: spare, look: .light)
        // Out a little, so s-1 is still on the screen where it goes.
        element("board", in: app).pinch(withScale: 0.5, velocity: -1)
        Thread.sleep(forTimeInterval: 0.5)
        let card = element("board-card-s-1", in: app)
        let was = card.frame
        let zoom = was.width / 288
        try FakeMachine.state(spare, "moved")
        XCTAssertTrue(Board.waitUntil { abs(card.frame.minX - was.minX) > 1 }, "s-1 didn't move")
        XCTAssertEqual(card.frame.minX - was.minX, -380 * zoom, accuracy: 2)
        XCTAssertEqual(card.frame.minY, was.minY, accuracy: 1)
        XCTAssertEqual(element("board-frame-f-checkout", in: app).label, "Checkout, frame")
    }

    /// MOB-207: a card opens its chat, a view its page full screen, and a
    /// ticket with no session yet says so; on an iPad the first tap
    /// selects.
    @MainActor
    func testTapsOpenChatsPagesAndTickets() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try Board.openShop(on: spare, look: .light)

        Board.open(element("board-ticket-t-6", in: app))
        let alert = app.alerts["It hasn’t started yet."]
        XCTAssertTrue(alert.waitForExistence(timeout: 5), "no word that it hasn't started")
        XCTAssertTrue(alert.staticTexts["Waiting for its turn"].exists)
        alert.buttons["OK"].tap()

        Board.fit(app)
        Board.open(element("board-view-9b0c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", in: app))
        XCTAssertTrue(element("page-screen", in: app).waitForExistence(timeout: 10), "no page")
        XCTAssertTrue(app.navigationBars["Basket sizes"].exists)
        element("page-done", in: app).tap()

        Board.open(element("board-card-s-3", in: app))
        let title = element("chat-title", in: app)
        XCTAssertTrue(title.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(title.label.hasPrefix("Move the totals into one place"), title.label)
    }

    /// MOB-205: on a server's board, the others' avatars at the top, and
    /// a pointer with its login where it is.
    @MainActor
    func testWhoElseIsOnAServersBoard() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "box")
        let app = try Board.open("p-api", named: "API", on: spare, look: .dark)
        let peers = element("board-peers", in: app)
        XCTAssertTrue(peers.waitForExistence(timeout: 10), "no one on the board")
        XCTAssertEqual(peers.label, "On the board: sam, ana")
        Look.dark.waitForIt(in: element("board", in: app))
        Board.shots("board-peers", look: .dark, in: self) { Board.fit(app) }
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        Board.element(id, in: app)
    }
}
