import XCTest

/// Pairing (27 MOB-010…MOB-020) with the fake machine, which makes links
/// with fresh codes and redeems them as a Mac does: `Paste link`, a link
/// opening the app, Settings with Remove, and nothing reachable.
final class PairingUITests: XCTestCase {
    /// MOB-013, MOB-015: `Paste link`, as the simulator pairs, then each
    /// machine as it pairs, and its projects once `Done`.
    @MainActor
    func testAPastedLinkPairsInLight() throws {
        try aPastedLinkPairs(.light)
    }

    @MainActor
    func testAPastedLinkPairsInDark() throws {
        try aPastedLinkPairs(.dark)
    }

    @MainActor
    private func aPastedLinkPairs(_ look: Look) throws {
        let machine = try FakeMachine.url()
        let app = launch(look)

        let paste = app.buttons["paste-link"]
        XCTAssertTrue(paste.waitForExistence(timeout: 10), "no Paste Link with no machines")
        look.waitForIt()
        Screenshots.take("pair-none", look: look, in: self)
        paste.tap()

        let field = app.textFields["pair-link"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        field.typeText(try FakeMachine.pairLink(machine))
        app.buttons["pair-go"].tap()

        let studio = target("Studio", in: app)
        XCTAssertTrue(studio.waitForExistence(timeout: 10))
        XCTAssertTrue(waitFor(studio, label: "Studio, Mac, Paired"), "never paired: \(studio.label)")
        look.waitForIt(in: app.collectionViews["pair-sheet"])
        Screenshots.take("pair-paired", look: look, in: self)

        app.buttons["Done"].tap()
        Columns.showSidebar(app)
        let shop = project("p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30), "the paired machine's projects never showed")
        XCTAssertTrue(app.staticTexts["Studio"].exists)

        let calls = FakeMachine.calls()
        XCTAssertTrue(calls.contains(#""call":"pair:redeem""#), calls)
        XCTAssertTrue(calls.contains(#""platform":"iphone""#) || calls.contains(#""platform":"ipad""#), calls)
    }

    /// MOB-013: the `nodus` scheme opens the app with the link, which pairs
    /// it. Then it's kept: the app starts again with it.
    @MainActor
    func testALinkOpensTheAppAndPairs() throws {
        let app = launch(nil)
        try open(try FakeMachine.pairLink(try FakeMachine.url()), in: app)
        XCTAssertTrue(waitFor(target("Studio", in: app), label: "Studio, Mac, Paired"))
        app.buttons["Done"].tap()
        Columns.showSidebar(app)
        XCTAssertTrue(project("p-shop", in: app).waitForExistence(timeout: 30))

        // Kept between launches, with its token in the Keychain (MOB-018).
        app.terminate()
        app.launchArguments.removeAll { $0 == "-NodusForgetMachines" }
        app.launch()
        Columns.showSidebar(app)
        XCTAssertTrue(project("p-shop", in: app).waitForExistence(timeout: 30), "the machine wasn't kept")
    }

    /// MOB-019: Settings lists the machine, with its address and when it
    /// last connected, and `Remove` forgets it.
    @MainActor
    func testSettingsListsTheMachineAndRemovesIt() throws {
        let machine = try FakeMachine.url()
        let app = launch(.light)
        try open(try FakeMachine.pairLink(machine), in: app)
        XCTAssertTrue(waitFor(target("Studio", in: app), label: "Studio, Mac, Paired"))
        app.buttons["Done"].tap()
        Columns.showSidebar(app)
        XCTAssertTrue(project("p-shop", in: app).waitForExistence(timeout: 30))
        // A tap that lands as an iPad's form sheet closes, or on its
        // overlaid sidebar, only closes it; a person taps again. (Were the
        // app to drop Settings once asked for, another tap wouldn't help.)
        let settings = app.collectionViews["settings-list"]
        for _ in 0..<3 where !settings.exists {
            app.buttons["settings"].tap()
            _ = settings.waitForExistence(timeout: 3)
        }
        let remove = app.buttons["remove-Studio"]
        XCTAssertTrue(remove.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts[machine].exists, "no address")
        XCTAssertTrue(app.staticTexts["Connected now"].waitForExistence(timeout: 10))
        Look.light.waitForIt(in: app.collectionViews["settings-list"])
        Screenshots.take("settings-machines", look: .light, in: self)

        remove.tap()
        // The dialog's own Remove, not the row's.
        let confirm = app.sheets.buttons["Remove"].exists ? app.sheets.buttons["Remove"] : app.buttons["Remove"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5))
        confirm.tap()
        XCTAssertTrue(app.staticTexts["No machines yet"].waitForExistence(timeout: 10))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.buttons["paste-link"].waitForExistence(timeout: 10))

        app.terminate()
        app.launchArguments.removeAll { $0 == "-NodusForgetMachines" }
        app.launch()
        XCTAssertTrue(app.buttons["paste-link"].waitForExistence(timeout: 10), "a removed machine came back")
    }

    /// MOB-017: when nothing in the link answers, `Turn on Tailscale on
    /// this phone`, with `Open Tailscale` and `Try Again`.
    @MainActor
    func testNothingReachableSaysTurnOnTailscale() throws {
        let spare = try FakeMachine.spare()
        let link = try FakeMachine.pairLink(spare)
        try FakeMachine.stop(spare)

        let app = launch(.light)
        try open(link, in: app)
        XCTAssertTrue(waitFor(target("Studio", in: app), label: "Studio, Mac, Can’t reach Studio"))
        XCTAssertTrue(app.staticTexts["Turn on Tailscale on this phone"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["Open Tailscale"].exists)
        XCTAssertTrue(app.buttons["Try Again"].exists)
        Look.light.waitForIt(in: app.collectionViews["pair-sheet"])
        Screenshots.take("pair-unreachable", look: .light, in: self)
    }

    /// MOB-011: a link that isn't one says so.
    @MainActor
    func testALinkThatIsntOneSaysSo() throws {
        let app = launch(nil)
        app.buttons["paste-link"].tap()
        let field = app.textFields["pair-link"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        field.typeText("https://example.com")
        app.buttons["pair-go"].tap()
        let problem = app.staticTexts["pair-problem"]
        XCTAssertTrue(problem.waitForExistence(timeout: 10))
        XCTAssertEqual(problem.label, "That isn’t a Nodus pairing code.")
    }

    // ---- helpers

    /// Starts the app with no machines, in `look` when there's one.
    @MainActor
    private func launch(_ look: Look?) -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines"]
        if let look {
            app.launchArguments += ["-NodusAppearance", look.rawValue]
        }
        app.launch()
        return app
    }

    /// Opens `link` from outside the app, as the Camera does.
    @MainActor
    private func open(_ link: String, in app: XCUIApplication) throws {
        XCUIDevice.shared.system.open(try XCTUnwrap(URL(string: link)))
        Springboard.allowOpen()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
    }

    @MainActor
    private func target(_ name: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "pair-\(name)").firstMatch
    }

    @MainActor
    private func project(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "project-\(id)").firstMatch
    }
}

/// Waits until `element`'s label is `label`.
@MainActor
func waitFor(_ element: XCUIElement, label: String, timeout: TimeInterval = 20) -> Bool {
    let matches = NSPredicate(format: "label == %@", label)
    return XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: matches, object: element)], timeout: timeout)
        == .completed
}

/// Waits until `element`'s label starts with `start`.
@MainActor
func waitFor(_ element: XCUIElement, labelStartingWith start: String, timeout: TimeInterval = 20) -> Bool {
    let matches = NSPredicate(format: "label BEGINSWITH %@", start)
    return XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: matches, object: element)], timeout: timeout)
        == .completed
}
