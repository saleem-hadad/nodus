import XCTest

/// Opening a project's board, and finding, tapping and dragging what's on
/// it, for the board's UI tests (27 S17, S18).
@MainActor
enum Board {
    /// Shop's board in the fixtures, on `machine` alone, once s-1 is drawn.
    static func openShop(on machine: String, look: Look) throws -> XCUIApplication {
        let app = try open("p-shop", named: "Shop", on: machine, look: look)
        XCTAssertTrue(element("board-card-s-1", in: app).waitForExistence(timeout: 20), "no s-1 on the board")
        return app
    }

    /// Launches on `machine` alone, opens the project and its Board tab,
    /// and waits for the board.
    static func open(_ project: String, named name: String, on machine: String, look: Look) throws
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
    static func fit(_ app: XCUIApplication) {
        let fit = element("board-fit", in: app)
        XCTAssertTrue(fit.waitForExistence(timeout: 5), "no Fit")
        fit.tap()
        Thread.sleep(forTimeInterval: 0.5)
    }

    /// Taps `thing`, twice on an iPad: the first tap selects (MOB-207).
    static func open(_ thing: XCUIElement) {
        XCTAssertTrue(thing.waitForExistence(timeout: 5), "no \(thing)")
        let at = middle(thing)
        at.tap()
        if Columns.iPad {
            Thread.sleep(forTimeInterval: 0.5)
            at.tap()
        }
    }

    static func middle(_ thing: XCUIElement) -> XCUICoordinate {
        thing.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    }

    /// A finger from the middle of `thing` to the middle of `place`,
    /// slowly, with no fling.
    static func drag(_ thing: XCUIElement, to place: XCUIElement) {
        drag(from: middle(thing), to: middle(place))
    }

    static func drag(from: XCUICoordinate, to: XCUICoordinate) {
        from.press(forDuration: 0.1, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0.3)
    }

    /// Screenshots after `ready`, as `Screenshots.turning` takes them (an
    /// iPad's in both orientations), once the canvas is in `look`'s
    /// colours. The board has no window behind it to sample.
    static func shots(_ name: String, look: Look, in test: XCTestCase, ready: () -> Void) {
        let orientations: [(UIDeviceOrientation, String?)] =
            Columns.iPad ? [(.portrait, "portrait"), (.landscapeLeft, "landscape")] : [(.portrait, nil)]
        for (orientation, word) in orientations {
            if Columns.iPad {
                XCUIDevice.shared.orientation = orientation
                Thread.sleep(forTimeInterval: 1.5)
            }
            ready()
            Thread.sleep(forTimeInterval: 0.5)
            Screenshots.take(word.map { "\(name)-\($0)" } ?? name, look: look, in: test)
        }
        if Columns.iPad {
            XCUIDevice.shared.orientation = .portrait
            Thread.sleep(forTimeInterval: 1)
        }
    }

    static func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    static func waitUntil(timeout: TimeInterval = 15, _ done: () -> Bool) -> Bool {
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
