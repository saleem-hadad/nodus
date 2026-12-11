import XCTest

/// A project's tabs (27 MOB-115, MOB-116): Sessions lists its Claude cards,
/// kept up by the machine's events (MOB-208), Rails its rails
/// (RailsUITests) and Board its board (BoardUITests). On an iPad, the
/// project sits beside the sidebar, and its board fills the detail
/// (MOB-210).
final class ProjectTabsUITests: XCTestCase {
    @MainActor func testAProjectsTabsInLight() throws { try aProjectsTabs(.light) }
    @MainActor func testAProjectsTabsInDark() throws { try aProjectsTabs(.dark) }

    @MainActor
    private func aProjectsTabs(_ look: Look) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", spare, "-NodusAppearance", look.rawValue]
        app.launch()

        Columns.showSidebar(app)
        let shop = element("project-p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30))
        shop.tap()
        XCTAssertTrue(app.navigationBars["Shop"].waitForExistence(timeout: 10), "Shop didn't open")
        XCTAssertTrue(element("project-title", in: app).label.contains("Studio"), "no machine under its name")

        // The board's Claude cards, the most recently active first: not its
        // rail's session, its terminal or its archived card.
        let rows = ["session-s-3", "session-s-1", "session-s-5"].map { element($0, in: app) }
        for row in rows {
            XCTAssertTrue(row.waitForExistence(timeout: 20), "no \(row.description)")
        }
        XCTAssertEqual(rows.map(\.frame.minY), rows.map(\.frame.minY).sorted())
        for kept in ["session-s-4", "session-s-7", "session-s-8"] {
            XCTAssertFalse(element(kept, in: app).exists, "\(kept) is listed")
        }
        XCTAssertTrue(rows[0].label.hasPrefix("Working, Move the totals into one place, "), rows[0].label)
        XCTAssertTrue(rows[1].label.hasPrefix("Waiting on you, Fix the checkout total, Each line"), rows[1].label)
        XCTAssertTrue(rows[2].label.hasPrefix("Done, Tidy the README"), rows[2].label)
        Screenshots.turning("project-sessions", look: look, in: self)

        tab("Rails", in: app)
        XCTAssertTrue(element("rail-r-build", in: app).waitForExistence(timeout: 10), "no rails")
        Screenshots.turning("project-rails", look: look, in: self)
        tab("Board", in: app)
        XCTAssertTrue(element("board", in: app).waitForExistence(timeout: 10), "no board")
        XCTAssertTrue(element("board-card-s-1", in: app).waitForExistence(timeout: 10), "no s-1 on the board")
        Screenshots.turning("project-board", look: look, in: self)
        tab("Sessions", in: app)

        // MOB-208: the machine says the sessions are done and the board
        // changed; the list follows, with no asking.
        try FakeMachine.state(spare, "none")
        XCTAssertTrue(
            waitFor(rows[1], labelStartingWith: "Done, Fix the checkout total, The total is rounded once"),
            rows[1].label)
        XCTAssertTrue(waitFor(rows[0], labelStartingWith: "Done, Move the totals into one place"), rows[0].label)
    }

    @MainActor
    private func tab(_ name: String, in app: XCUIApplication) {
        let tabs = app.segmentedControls["project-tabs"]
        let button = tabs.exists ? tabs.buttons[name] : app.buttons[name]
        XCTAssertTrue(button.waitForExistence(timeout: 5), "no \(name) tab")
        button.tap()
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }
}
