import XCTest

/// A project's rails at a glance (27 MOB-180…MOB-184), on Shop's three
/// rails in the fixtures: Building, whose T-4 needs you, Review and
/// Release, paused. Each test has a spare fake machine of its own, since
/// settling a ticket changes the machine's board.
final class RailsUITests: XCTestCase {
    @MainActor func testShopsRailsInLight() throws { try shopsRails(.light) }
    @MainActor func testShopsRailsInDark() throws { try shopsRails(.dark) }

    /// MOB-180, MOB-181: each rail's name and counts, its tickets in needs
    /// order with what each is doing, the places of those that moved on
    /// last, and Release's footer; Retry and Mark done only on T-4.
    @MainActor
    private func shopsRails(_ look: Look) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try openShopsRails(on: spare, look: look)

        let building = element("rail-r-build", in: app)
        XCTAssertEqual(building.label, "Building, 2 waiting · 1 needs you · 3 moved on")
        let rows = ["t-4", "t-6", "t-5", "t-1", "t-2", "t-3"].map { element("ticket-r-build-\($0)", in: app) }
        for row in rows {
            show(row, in: app)
            XCTAssertTrue(row.exists, "no \(row.description)")
        }
        XCTAssertTrue(
            rows[0].label.hasPrefix("T-4  Add the CSV export, Needs you: Checks failed: the export test"),
            rows[0].label)
        XCTAssertTrue(rows[1].label.hasSuffix("Waiting for its turn"), rows[1].label)
        XCTAssertTrue(rows[2].label.hasSuffix("Waiting for T-4"), rows[2].label)
        XCTAssertTrue(rows[3].label.hasSuffix("Moved on to Review"), rows[3].label)
        XCTAssertTrue(element("retry-t-4", in: app).exists, "no Retry on T-4")
        XCTAssertTrue(element("mark-done-t-4", in: app).exists, "no Mark done on T-4")
        XCTAssertEqual(app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'retry-'")).count, 1)
        top(of: app)
        let tops = rows.prefix(3).map(\.frame.minY)
        XCTAssertEqual(tops, tops.sorted(), "not in needs order")
        Screenshots.turning("rails", look: look, in: self) { _ in top(of: app) }

        let review = element("rail-r-review", in: app)
        show(review, in: app)
        XCTAssertEqual(review.label, "Review, 1 waiting · 1 working · 1 moved on")
        let checking = element("ticket-r-review-t-2", in: app)
        show(checking, in: app)
        XCTAssertTrue(checking.label.hasSuffix("Checking"), checking.label)
        let release = element("rail-r-release", in: app)
        show(release, in: app)
        XCTAssertEqual(release.label, "Release, 1 waiting · 1 done")
        let footer = element("rail-footer-r-release", in: app)
        show(footer, in: app)
        XCTAssertEqual(footer.label, "Paused")
        Screenshots.turning("rails-end", look: look, in: self) { _ in
            list(in: app).swipeUp()
            list(in: app).swipeUp()
        }

        // MOB-182: a ticket with no session yet says so; one with a
        // session opens its chat.
        top(of: app)
        rows[1].tap()
        let alert = app.alerts["It hasn’t started yet."]
        XCTAssertTrue(alert.waitForExistence(timeout: 5), "no word that it hasn't started")
        XCTAssertTrue(alert.staticTexts["Waiting for its turn"].exists)
        alert.buttons["OK"].tap()
        rows[0].tap()
        let title = element("chat-title", in: app)
        XCTAssertTrue(title.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(title.label.hasPrefix("T-4 Add the CSV export"), title.label)
    }

    /// MOB-183: Retry sends `rails:retry` for the ticket to its machine at
    /// once, and the rail follows the machine's board (MOB-184): T-4 works
    /// again, its tries starting over (RAIL-084), with no Retry left.
    @MainActor
    func testRetrySendsRailsRetry() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try openShopsRails(on: spare, look: .light)

        let retry = element("retry-t-4", in: app)
        XCTAssertTrue(retry.waitForExistence(timeout: 10))
        retry.tap()
        let t4 = element("ticket-r-build-t-4", in: app)
        XCTAssertTrue(waitFor(t4, labelEndingWith: "Working"), t4.label)
        XCTAssertTrue(waitUntil { !retry.exists }, "Retry stayed")
        XCTAssertEqual(element("rail-r-build", in: app).label, "Building, 2 waiting · 1 working · 3 moved on")
        let calls = try FakeMachine.calls(of: spare).filter { ($0["call"] as? String)?.hasPrefix("rails:") == true }
        XCTAssertEqual(calls.count, 1, "\(calls)")
        XCTAssertEqual(calls.first?["call"] as? String, "rails:retry")
        XCTAssertEqual(calls.first?["args"] as? [String: String], ["projectId": "p-shop", "ticketId": "t-4"])
    }

    /// MOB-183: Mark done asks first, `Mark T-4 done? Its rail moves on.`;
    /// Cancel sends nothing, and Mark done sends `rails:mark-done`, after
    /// which T-4 waits on Review and Building keeps its place.
    @MainActor
    func testMarkDoneAsksFirst() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = try openShopsRails(on: spare, look: .dark)

        let markDone = element("mark-done-t-4", in: app)
        XCTAssertTrue(markDone.waitForExistence(timeout: 10))
        markDone.tap()
        let ask = app.alerts["Mark T-4 done?"]
        XCTAssertTrue(ask.waitForExistence(timeout: 5), "it didn't ask")
        XCTAssertTrue(ask.staticTexts["Its rail moves on."].exists)
        ask.buttons["Cancel"].tap()
        XCTAssertTrue(waitUntil { !ask.exists })
        let settled = { try FakeMachine.calls(of: spare).filter { ($0["call"] as? String)?.hasPrefix("rails:") == true } }
        XCTAssertEqual(try settled().count, 0, "Cancel sent a call")

        markDone.tap()
        XCTAssertTrue(ask.waitForExistence(timeout: 5))
        // The alert's button, not its words.
        ask.buttons.matching(NSPredicate(format: "label == 'Mark done'")).firstMatch.tap()
        let moved = element("ticket-r-build-t-4", in: app)
        XCTAssertTrue(waitFor(moved, labelEndingWith: "Moved on to Review"), moved.label)
        let onReview = element("ticket-r-review-t-4", in: app)
        show(onReview, in: app)
        XCTAssertTrue(onReview.label.hasSuffix("Waiting for its turn"), onReview.label)
        let calls = try settled()
        XCTAssertEqual(calls.map { $0["call"] as? String }, ["rails:mark-done"])
        XCTAssertEqual(calls.first?["args"] as? [String: String], ["projectId": "p-shop", "ticketId": "t-4"])
    }

    /// MOB-107: a ticket's row in What needs you swipes to Retry, which
    /// sends `rails:retry`, and the row goes as the machine says the
    /// ticket no longer needs you.
    @MainActor
    func testATicketsRowSwipesToRetry() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", spare, "-NodusAppearance", "light"]
        app.launch()

        let row = element("need-p-shop-s-4", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 30), "no T-4 in What needs you")
        // A loaded simulator can take a swipe too slowly to open the row.
        let retry = app.buttons["Retry"]
        for _ in 0..<3 where !retry.exists {
            row.swipeLeft()
            _ = retry.waitForExistence(timeout: 3)
        }
        XCTAssertTrue(retry.exists, "no Retry behind the row")
        XCTAssertTrue(app.buttons["Mark done"].exists, "no Mark done behind the row")
        retry.tap()
        XCTAssertTrue(waitUntil { !row.exists }, "the row stayed")
        let calls = try FakeMachine.calls(of: spare).filter { ($0["call"] as? String)?.hasPrefix("rails:") == true }
        XCTAssertEqual(calls.map { $0["call"] as? String }, ["rails:retry"])
        XCTAssertEqual(calls.first?["args"] as? [String: String], ["projectId": "p-shop", "ticketId": "t-4"])
    }

    /// Launches on `machine` alone, opens Shop and its Rails tab, and waits
    /// for Building.
    @MainActor
    private func openShopsRails(on machine: String, look: Look) throws -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", machine, "-NodusAppearance", look.rawValue]
        app.launch()
        Columns.showSidebar(app)
        let shop = element("project-p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30), "no Shop")
        shop.tap()
        XCTAssertTrue(app.navigationBars["Shop"].waitForExistence(timeout: 10), "Shop didn't open")
        let tabs = app.segmentedControls["project-tabs"]
        let rails = tabs.exists ? tabs.buttons["Rails"] : app.buttons["Rails"]
        XCTAssertTrue(rails.waitForExistence(timeout: 5), "no Rails tab")
        // An iPad in portrait can leave the sidebar over the project: a tap
        // on the detail beside puts it away.
        if Columns.iPad, !waitUntil(timeout: 3, { rails.isHittable }) {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        }
        XCTAssertTrue(waitUntil { rails.isHittable }, "the Rails tab is covered")
        rails.tap()
        XCTAssertTrue(element("rail-r-build", in: app).waitForExistence(timeout: 20), "no rails")
        return app
    }

    /// Back to the top of the list.
    @MainActor
    private func top(of app: XCUIApplication) {
        let first = element("rail-r-build", in: app)
        for _ in 0..<6 where !(first.exists && first.isHittable) {
            list(in: app).swipeDown()
        }
    }

    /// The rails' list: on an iPad the middle of the screen is the detail,
    /// so a swipe there doesn't scroll it.
    @MainActor
    private func list(in app: XCUIApplication) -> XCUIElement {
        let list = app.collectionViews["rails"]
        return list.exists ? list : app
    }

    /// Scrolls the rails' list on until `element` is on it.
    @MainActor
    private func show(_ element: XCUIElement, in app: XCUIApplication) {
        for _ in 0..<8 where !(element.exists && element.isHittable) {
            list(in: app).swipeUp()
        }
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    @MainActor
    private func waitFor(_ element: XCUIElement, labelEndingWith end: String, timeout: TimeInterval = 15) -> Bool {
        waitUntil(timeout: timeout) { element.exists && element.label.hasSuffix(end) }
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
