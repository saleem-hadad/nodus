import XCTest

/// Claude's dialogs (27 MOB-144…MOB-149), in s-1, Fix the checkout total,
/// on a spare fake machine in `states/dialog`: its Claude asks in its
/// terminal to run a command, in Claude Code's own output, recorded, which
/// the machine streams as the session's screen at 100 × 30. The spare
/// records every call it gets.
final class DialogUITests: XCTestCase {
    @MainActor func testAPermissionAskInLight() throws { try permission(.light, pick: true) }
    @MainActor func testAPermissionAskInDark() throws { try permission(.dark, pick: false) }

    /// MOB-144…MOB-147, MOB-075: the sheet comes up with the question and
    /// its options as buttons; Show terminal shows the screen; `Yes` sends
    /// its number, with the session opened at the size it has and never
    /// resized, and the sheet goes as the dialog leaves the screen.
    @MainActor
    private func permission(_ look: Look, pick: Bool) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "dialog")
        let app = launch(spare, look: look)
        try open(in: app)

        let sheet = element("dialog", in: app)
        XCTAssertTrue(sheet.waitForExistence(timeout: 30), "no sheet")
        let question = element("dialog-question", in: app)
        XCTAssertTrue(question.waitForExistence(timeout: 5), "no question")
        XCTAssertTrue(question.label.contains("python3 -c"), question.label)
        XCTAssertTrue(question.label.contains("Do you want to proceed?"), question.label)
        let yes = element("dialog-option-0", in: app)
        XCTAssertEqual(yes.label, "Yes")
        XCTAssertEqual(element("dialog-option-1", in: app).label, "Yes, and don’t ask again for: python3 *")
        XCTAssertEqual(element("dialog-option-2", in: app).label, "No")
        XCTAssertFalse(element("dialog-option-3", in: app).exists)
        XCTAssertTrue(element("dialog-cancel", in: app).exists, "no Cancel")
        look.waitForIt(in: sheet)
        Thread.sleep(forTimeInterval: 0.5)
        Screenshots.take("dialog", look: look, in: self)

        // MOB-147: the screen itself, read only.
        let show = element("dialog-show-terminal", in: app)
        show.tap()
        let terminal = element("dialog-terminal", in: app)
        XCTAssertTrue(terminal.waitForExistence(timeout: 5), "no terminal")
        XCTAssertTrue(terminal.label.contains("Do you want to proceed?"), terminal.label)
        XCTAssertTrue(terminal.label.contains("Esc to cancel"), terminal.label)
        sheet.swipeUp()
        Thread.sleep(forTimeInterval: 1)
        Screenshots.take("dialog-terminal", look: look, in: self)
        guard pick else { return }

        // MOB-146: Yes is its number, and nothing else is typed.
        sheet.swipeDown(velocity: .slow)
        Thread.sleep(forTimeInterval: 0.5)
        if !yes.isHittable {
            show.tap()
        }
        XCTAssertTrue(waitUntil(5) { yes.isHittable }, "Yes is out of reach")
        yes.tap()
        XCTAssertTrue(waitUntil(15) { !sheet.exists }, "the sheet stayed after the dialog went")
        XCTAssertFalse(element("chat-needs-you", in: app).exists, "nothing waits in the header")

        let calls = try FakeMachine.calls(of: spare)
        let opens = calls.filter { $0["call"] as? String == "session:open" }
        XCTAssertFalse(opens.isEmpty, "the session wasn't opened")
        for open in opens {
            let args = try XCTUnwrap(open["args"] as? [String: Any])
            XCTAssertEqual(args["sessionId"] as? String, "s-1")
            XCTAssertNil(args["cols"], "opened at the phone's size: \(args)")
            XCTAssertNil(args["rows"], "opened at the phone's size: \(args)")
        }
        let writes = calls.filter { $0["call"] as? String == "session:write" }
            .compactMap { ($0["args"] as? [String: Any])?["data"] as? String }
        XCTAssertEqual(writes, ["1"])
        XCTAssertFalse(calls.contains { $0["call"] as? String == "session:resize" }, "the terminal was resized")
    }

    /// MOB-149: closed by hand, the sheet waits in the chat's header, and
    /// comes back from it; Cancel is Esc.
    @MainActor func testClosedByHandItWaitsInTheHeader() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "dialog")
        let app = launch(spare, look: .light)
        try open(in: app)
        let sheet = element("dialog", in: app)
        XCTAssertTrue(sheet.waitForExistence(timeout: 30), "no sheet")
        element("dialog-close", in: app).tap()
        XCTAssertTrue(waitUntil(10) { !sheet.exists }, "the sheet didn't close")

        let header = element("chat-needs-you", in: app)
        XCTAssertTrue(header.waitForExistence(timeout: 5), "nothing in the header")
        Look.light.waitForIt()
        Screenshots.take("dialog-waiting", look: .light, in: self)
        header.tap()
        XCTAssertTrue(sheet.waitForExistence(timeout: 10), "the sheet didn't come back")

        element("dialog-cancel", in: app).tap()
        XCTAssertTrue(waitUntil(15) { !sheet.exists }, "the sheet stayed after Cancel")
        let writes = try FakeMachine.calls(of: spare).filter { $0["call"] as? String == "session:write" }
            .compactMap { ($0["args"] as? [String: Any])?["data"] as? String }
        XCTAssertEqual(writes, ["\u{1b}"])
    }

    // MARK: - Helpers

    @MainActor
    private func launch(_ machine: String, look: Look) -> XCUIApplication {
        if Columns.iPad {
            XCUIDevice.shared.orientation = .landscapeLeft
        }
        addTeardownBlock { @MainActor in XCUIDevice.shared.orientation = .portrait }
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", machine, "-NodusAppearance", look.rawValue]
        app.launch()
        return app
    }

    /// Opens s-1's chat from Shop.
    @MainActor
    private func open(in app: XCUIApplication) throws {
        Columns.showSidebar(app)
        let shop = element("project-p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 45), "no Shop")
        shop.tap()
        let row = element("session-s-1", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 45), "no s-1")
        row.tap()
        let heading = element("chat-title", in: app)
        XCTAssertTrue(heading.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(heading.label.hasPrefix("Fix the checkout total"), heading.label)
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    private func waitUntil(_ seconds: Double = 10, _ done: () -> Bool) -> Bool {
        let deadline = Date.now.addingTimeInterval(seconds)
        while Date.now < deadline {
            if done() {
                return true
            }
            Thread.sleep(forTimeInterval: 0.2)
        }
        return done()
    }
}
