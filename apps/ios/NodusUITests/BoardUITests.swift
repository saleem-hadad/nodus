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
        let app = try openShopsBoard(on: spare, look: look)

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
        shots("board-1-fit", look: look) { fit(app) }
        // A drag brings the Checkout frame to the middle, and a pinch
        // there brings it closer, about the fingers.
        let checkout = element("board-frame-f-checkout", in: app)
        shots("board-2-near", look: look) {
            fit(app)
            drag(checkout, to: board)
            board.pinch(withScale: 2, velocity: 2)
        }
        let near = element("board-card-s-1", in: app).frame
        XCTAssertGreaterThan(near.width, fitted.width * 1.5, "the pinch didn't zoom")
        XCTAssertTrue(board.frame.intersects(near), "the drag didn't bring the frame over")
        // Closer still: a card and the sticker on it.
        shots("board-3-close", look: look) {
            fit(app)
            drag(checkout, to: board)
            board.pinch(withScale: 4, velocity: 2)
        }
        XCTAssertGreaterThan(element("board-card-s-1", in: app).frame.width, fitted.width * 2.5)
        // Fit shows everything again, at whatever size the columns left it.
        fit(app)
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
        let app = try openShopsBoard(on: spare, look: .light)
        // Out a little, so s-1 is still on the screen where it goes.
        element("board", in: app).pinch(withScale: 0.5, velocity: -1)
        Thread.sleep(forTimeInterval: 0.5)
        let card = element("board-card-s-1", in: app)
        let was = card.frame
        let zoom = was.width / 288
        try FakeMachine.state(spare, "moved")
        XCTAssertTrue(waitUntil { abs(card.frame.minX - was.minX) > 1 }, "s-1 didn't move")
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
        let app = try openShopsBoard(on: spare, look: .light)

        tap(element("board-ticket-t-6", in: app), in: app)
        let alert = app.alerts["It hasn’t started yet."]
        XCTAssertTrue(alert.waitForExistence(timeout: 5), "no word that it hasn't started")
        XCTAssertTrue(alert.staticTexts["Waiting for its turn"].exists)
        alert.buttons["OK"].tap()

        fit(app)
        tap(element("board-view-9b0c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", in: app), in: app)
        XCTAssertTrue(element("page-screen", in: app).waitForExistence(timeout: 10), "no page")
        XCTAssertTrue(app.navigationBars["Basket sizes"].exists)
        element("page-done", in: app).tap()

        tap(element("board-card-s-3", in: app), in: app)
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
        let app = try openBoard(of: "p-api", named: "API", on: spare, look: .dark)
        let peers = element("board-peers", in: app)
        XCTAssertTrue(peers.waitForExistence(timeout: 10), "no one on the board")
        XCTAssertEqual(peers.label, "On the board: sam, ana")
        Look.dark.waitForIt(in: element("board", in: app))
        shots("board-peers", look: .dark) { fit(app) }
    }

    // MARK: Helpers

    @MainActor
    private func openShopsBoard(on machine: String, look: Look) throws -> XCUIApplication {
        let app = try openBoard(of: "p-shop", named: "Shop", on: machine, look: look)
        XCTAssertTrue(element("board-card-s-1", in: app).waitForExistence(timeout: 20), "no s-1 on the board")
        return app
    }

    /// Launches on `machine` alone, opens the project and its Board tab,
    /// and waits for the board.
    @MainActor
    private func openBoard(of project: String, named name: String, on machine: String, look: Look) throws
        -> XCUIApplication
    {
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", machine, "-NodusAppearance", look.rawValue]
        app.launch()
        Columns.showSidebar(app)
        let row = element("project-\(project)", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 30), "no \(name)")
        row.tap()
        XCTAssertTrue(app.navigationBars[name].waitForExistence(timeout: 10), "\(name) didn't open")
        let tabs = app.segmentedControls["project-tabs"]
        let tab = tabs.exists ? tabs.buttons["Board"] : app.buttons["Board"]
        XCTAssertTrue(tab.waitForExistence(timeout: 5), "no Board tab")
        // An iPad in portrait can leave the sidebar over the project: a tap
        // on the detail beside puts it away.
        if Columns.iPad, !waitUntil(timeout: 3, { tab.isHittable }) {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        }
        XCTAssertTrue(waitUntil { tab.isHittable }, "the Board tab is covered")
        // A tap while the columns still move can be lost.
        for _ in 0..<3 where !tab.isSelected {
            tab.tap()
            _ = waitUntil(timeout: 3) { tab.isSelected }
        }
        XCTAssertTrue(element("board", in: app).waitForExistence(timeout: 20), "no board")
        if Columns.iPad {
            // The board fills the detail; put the sidebar away.
            let fit = element("board-fit", in: app)
            if !waitUntil(timeout: 3, { fit.isHittable }) {
                app.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
            }
        }
        return app
    }

    /// Fit (MOB-200), and the board as it then shows.
    @MainActor
    private func fit(_ app: XCUIApplication) {
        let fit = element("board-fit", in: app)
        XCTAssertTrue(fit.waitForExistence(timeout: 5), "no Fit")
        fit.tap()
        Thread.sleep(forTimeInterval: 0.5)
    }

    /// Taps `thing`, twice on an iPad: the first tap selects (MOB-207).
    @MainActor
    private func tap(_ thing: XCUIElement, in app: XCUIApplication) {
        XCTAssertTrue(thing.waitForExistence(timeout: 5), "no \(thing)")
        let at = thing.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        at.tap()
        if Columns.iPad {
            Thread.sleep(forTimeInterval: 0.5)
            at.tap()
        }
    }

    /// Drags the board from the middle of `thing` to the middle of
    /// `place`, slowly, with no fling.
    @MainActor
    private func drag(_ thing: XCUIElement, to place: XCUIElement) {
        let from = thing.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        let to = place.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0.3)
    }

    /// Screenshots after `ready`, as `Screenshots.turning` takes them (an
    /// iPad's in both orientations), once the canvas is in `look`'s
    /// colours. The board has no window behind it to sample.
    @MainActor
    private func shots(_ name: String, look: Look, ready: () -> Void) {
        let orientations: [(UIDeviceOrientation, String?)] =
            Columns.iPad ? [(.portrait, "portrait"), (.landscapeLeft, "landscape")] : [(.portrait, nil)]
        for (orientation, word) in orientations {
            if Columns.iPad {
                XCUIDevice.shared.orientation = orientation
                Thread.sleep(forTimeInterval: 1.5)
            }
            ready()
            Thread.sleep(forTimeInterval: 0.5)
            Screenshots.take(word.map { "\(name)-\($0)" } ?? name, look: look, in: self)
        }
        if Columns.iPad {
            XCUIDevice.shared.orientation = .portrait
            Thread.sleep(forTimeInterval: 1)
        }
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    @MainActor
    private func waitUntil(timeout: TimeInterval = 15, _ done: () -> Bool) -> Bool {
        let end = Date.now.addingTimeInterval(timeout)
        while Date.now < end {
            if done() {
                return true
            }
            Thread.sleep(forTimeInterval: 0.3)
        }
        return done()
    }
}
