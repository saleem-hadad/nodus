import XCTest

/// What needs you, Working now and the projects by machine (27 MOB-103…
/// MOB-113), from the fake machine's states: nothing, a few, many over a Mac
/// and a server, and a Mac gone to sleep. Screenshots in light and dark, and
/// on an iPad in portrait and landscape (MOB-210).
final class HomeUITests: XCTestCase {
    // MARK: nothing

    @MainActor func testNothingNeedsYouInLight() throws { try nothingNeedsYou(.light) }
    @MainActor func testNothingNeedsYouInDark() throws { try nothingNeedsYou(.dark) }

    /// MOB-108: `Nothing needs you.` beside the sparkle, and no Working now.
    @MainActor
    private func nothingNeedsYou(_ look: Look) throws {
        let app = try launch([try FakeMachine.spare(state: "none")], look)
        XCTAssertTrue(nothing(app).waitForExistence(timeout: 30), "it never said nothing needs you")
        if !Columns.iPad {
            XCTAssertTrue(project("p-shop", in: app).waitForExistence(timeout: 10))
        }
        XCTAssertFalse(app.staticTexts["Working now"].exists)
        XCTAssertEqual(needRows(app).count, 0)
        XCTAssertTrue(title("What needs you", in: app).exists)
        Screenshots.turning("home-none", look: look, in: self)
    }

    // MARK: a few

    @MainActor func testAFewNeedYouInLight() throws { try aFewNeedYou(.light) }
    @MainActor func testAFewNeedYouInDark() throws { try aFewNeedYou(.dark) }

    /// MOB-103…MOB-105, MOB-109, MOB-113: one of each kind, longest waiting
    /// first, each with its project, title, reason and wait; then what's
    /// working, read from the boards of the projects where something works.
    @MainActor
    private func aFewNeedYou(_ look: Look) throws {
        let app = try launch([try FakeMachine.spare()], look)
        let ticket = need("need-p-shop-s-4", in: app)
        XCTAssertTrue(ticket.waitForExistence(timeout: 30), "nothing needed you")
        XCTAssertTrue(title("What needs you · 4", in: app).waitForExistence(timeout: 10))
        let rows = ["need-p-shop-s-4", "need-p-shop-s-1", "need-p-site-s-2", "need-p-site-s-6"]
            .map { need($0, in: app) }
        for row in rows {
            XCTAssertTrue(row.waitForExistence(timeout: 10), row.description)
        }
        // Longest waiting first.
        XCTAssertEqual(rows.map(\.frame.minY), rows.map(\.frame.minY).sorted())
        XCTAssertTrue(ticket.label.hasPrefix("T-4 Add the CSV export, Shop · Needs you, "), ticket.label)
        XCTAssertTrue(ticket.label.hasSuffix("m"), "no wait: \(ticket.label)")
        XCTAssertTrue(rows[1].label.hasPrefix("Fix the checkout total, Shop · Waiting on you, "), rows[1].label)
        XCTAssertTrue(rows[2].label.hasPrefix("Pick the hero image, Website · A form to fill in"), rows[2].label)
        XCTAssertTrue(rows[3].label.hasPrefix("Sales this week, Website · Its Claude needs you"), rows[3].label)

        let working = ["working-s-3", "working-s-9"].map { need($0, in: app) }
        for row in working {
            XCTAssertTrue(row.waitForExistence(timeout: 20), "not working: \(row.description)")
        }
        XCTAssertTrue(working[0].label.hasPrefix("Move the totals into one place, Shop · "), working[0].label)

        let calls = FakeMachine.calls()
        for call in ["needs:list", "board:load"] {
            XCTAssertTrue(calls.contains(#""call":"\#(call)""#), "no \(call): \(calls)")
        }
        Screenshots.turning("home-few", look: look, in: self)
    }

    // MARK: many

    @MainActor func testManyNeedYouInLight() throws { try manyNeedYou(.light) }
    @MainActor func testManyNeedYouInDark() throws { try manyNeedYou(.dark) }

    /// More than a screen holds, from a Mac and a server at once: one list,
    /// longest waiting first, whichever machine each is on.
    @MainActor
    private func manyNeedYou(_ look: Look) throws {
        let app = try launch([try FakeMachine.spare(state: "many"), try FakeMachine.spare(state: "box")], look)
        XCTAssertTrue(title("What needs you · 15", in: app).waitForExistence(timeout: 30), "not 15")
        // Three days, then yesterday: the oldest at the top.
        let oldest = need("need-p-billing-t-12", in: app)
        XCTAssertTrue(oldest.waitForExistence(timeout: 10))
        XCTAssertTrue(oldest.label.hasSuffix(", 3d"), oldest.label)
        // 26 hours before: yesterday, or the day before just after midnight.
        let signups = need("need-p-data-s-d9", in: app).label
        XCTAssertTrue(signups.hasSuffix(", Yesterday") || signups.hasSuffix(", 2d"), signups)
        XCTAssertLessThan(oldest.frame.minY, need("need-p-data-s-d9", in: app).frame.minY)
        Screenshots.turning("home-many", look: look, in: self)

        // Box's, further down, among Studio's.
        let box = need("need-p-api-s-x1", in: app)
        // A drag, not a swipe: a swipe on a row of a loaded simulator can
        // land as a tap, which opens the row's project.
        let from = oldest.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -500)))
        XCTAssertTrue(box.waitForExistence(timeout: 10))
        XCTAssertTrue(box.label.hasPrefix("Rate-limit the export endpoint, API · Waiting on you"), box.label)
    }

    // MARK: a machine away

    @MainActor func testAMachineAwayInLight() throws { try aMachineAway(.light) }
    @MainActor func testAMachineAwayInDark() throws { try aMachineAway(.dark) }

    /// MOB-111: a Mac gone to sleep says `Asleep · last seen`, and what
    /// needed you there stays as it last was, dimmed, among a server's.
    @MainActor
    private func aMachineAway(_ look: Look) throws {
        let studio = try FakeMachine.spare()
        let app = try launch([studio, try FakeMachine.spare(state: "box")], look)
        XCTAssertTrue(title("What needs you · 7", in: app).waitForExistence(timeout: 30), "not 7")
        XCTAssertTrue(need("working-s-3", in: app).waitForExistence(timeout: 20))

        try FakeMachine.stop(studio)
        // The Mac's group is under what needs you, on an iPhone below the
        // fold.
        Columns.showSidebar(app)
        reveal(project("p-shop", in: app), in: app)
        let asleep = app.staticTexts["machine-state"]
        XCTAssertTrue(asleep.waitForExistence(timeout: 30), "it never went away")
        XCTAssertTrue(waitFor(asleep, labelStartingWith: "Asleep · last seen "), "not asleep: \(asleep.label)")
        Screenshots.turning("home-away-machines", look: look, in: self) { orientation in
            if orientation == .portrait {
                Columns.showSidebar(app)
            }
        }

        // What needed you there, as it last was.
        let first = need("need-p-shop-s-4", in: app)
        if !Columns.iPad {
            for _ in 0..<6 where !(first.exists && first.isHittable) {
                app.swipeDown()
            }
        }
        XCTAssertTrue(title("What needs you · 7", in: app).exists)
        XCTAssertTrue(need("need-p-shop-s-1", in: app).waitForExistence(timeout: 10))
        Screenshots.turning("home-away", look: look, in: self)
    }

    // MARK: kept live

    /// MOB-069, MOB-103: `ev:needs` changes the list as it comes, with no
    /// asking.
    @MainActor
    func testWhatNeedsYouIsKeptLive() throws {
        let spare = try FakeMachine.spare()
        let app = try launch([spare], nil)
        XCTAssertTrue(title("What needs you · 4", in: app).waitForExistence(timeout: 30))

        try FakeMachine.state(spare, "none")
        XCTAssertTrue(nothing(app).waitForExistence(timeout: 10), "ev:needs didn't empty it")
        XCTAssertTrue(title("What needs you", in: app).exists)

        try FakeMachine.state(spare, "many")
        XCTAssertTrue(title("What needs you · 12", in: app).waitForExistence(timeout: 10), "ev:needs didn't fill it")
        XCTAssertFalse(nothing(app).exists)
    }

    // MARK: the corner

    /// MOB-019, MOB-114: the gear opens Settings, and + is there to start
    /// something (StartUITests); on an iPad they're over the detail, where
    /// the corner is in portrait too.
    @MainActor
    func testTheGearOpensSettings() throws {
        let app = try launch([try FakeMachine.spare()], nil)
        XCTAssertTrue(title("What needs you · 4", in: app).waitForExistence(timeout: 30))
        let start = app.buttons["start"]
        XCTAssertTrue(start.exists)
        XCTAssertTrue(start.isEnabled)
        app.buttons["settings"].tap()
        XCTAssertTrue(app.collectionViews["settings-list"].waitForExistence(timeout: 10), "no Settings")
    }

    // MARK: helpers

    /// Starts the app with these machines and no others, in `look` when
    /// there's one.
    @MainActor
    private func launch(_ machines: [String], _ look: Look?) throws -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines"] + machines.flatMap { ["-NodusDevMachine", $0] }
        if let look {
            app.launchArguments += ["-NodusAppearance", look.rawValue]
        }
        app.launch()
        return app
    }

    @MainActor
    private func need(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    @MainActor
    private func needRows(_ app: XCUIApplication) -> XCUIElementQuery {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'need-'"))
    }

    @MainActor
    private func nothing(_ app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "nothing-needs-you").firstMatch
    }

    @MainActor
    private func project(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "project-\(id)").firstMatch
    }

    /// The home's title (MOB-113): the iPhone's, or the iPad's list's.
    @MainActor
    private func title(_ text: String, in app: XCUIApplication) -> XCUIElement {
        app.navigationBars[text]
    }
}
