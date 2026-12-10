import XCTest

/// What Claude shows in a chat (27 MOB-140…MOB-143), in s-2, Refresh the
/// landing page: a visual, a page and a form, against a spare fake machine
/// of its own, which records every call it gets. s-2 is running and idle,
/// so what's sent is typed in at once.
final class ShowsUITests: XCTestCase {
    /// MOB-140, CHAT-027: the form filled in by hand, and its answers reach
    /// the machine as the Mac's `<nodus-answers>` envelope; then it shows as
    /// answered.
    @MainActor func testAFormsAnswersReachTheMachine() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = launch(spare, look: .light)
        try open(in: app)

        let harbour = element("form-choice-0-1", in: app)
        let dusk = element("form-choice-0-0", in: app)
        XCTAssertTrue(dusk.waitForExistence(timeout: 20), "no form")
        reveal(harbour, in: app)
        harbour.tap()
        XCTAssertTrue(waitUntil { harbour.isSelected }, "Harbour isn't picked")
        dusk.tap()
        XCTAssertTrue(waitUntil { dusk.isSelected && !harbour.isSelected }, "one answer: Dusk alone")
        let home = element("form-choice-1-0", in: app)
        let pricing = element("form-choice-1-1", in: app)
        reveal(pricing, in: app)
        home.tap()
        pricing.tap()
        XCTAssertTrue(waitUntil { home.isSelected && pricing.isSelected }, "several answers")

        type("Brighter, please", into: element("form-note-0", in: app), in: app)
        let words = element("form-text-2", in: app)
        type("Make it shorter", into: words, in: app)
        // A written answer's Return is a new line: Done puts the keyboard away.
        let done = element("form-done", in: app)
        XCTAssertTrue(done.waitForExistence(timeout: 5), "no Done over the keyboard")
        done.tap()
        XCTAssertTrue(waitUntil(5) { !(words.value(forKey: "hasKeyboardFocus") as? Bool ?? false) }, "keyboard")
        let send = element("form-send", in: app)
        reveal(send, in: app)
        XCTAssertEqual(send.label, "Send answers")
        Thread.sleep(forTimeInterval: 1)
        Screenshots.take("form-filled", look: .light, in: self)
        send.tap()

        // It's typed in at Claude's prompt, as the Mac sends it.
        let sent = try waitForSend(spare)
        let text = try XCTUnwrap(sent?["text"] as? String, "no session:send: \(String(describing: sent))")
        XCTAssertTrue(text.hasPrefix("<nodus-answers to=\""), text)
        XCTAssertTrue(text.contains(" title=\"Pick the hero image\">\n"), text)
        for line in [
            "\"hero\": \"Dusk\"", "\"hero (note)\": \"Brighter, please\"", "\"Home\"", "\"Pricing\"",
            "\"headline\": \"Make it shorter\"",
        ] {
            XCTAssertTrue(text.contains(line), "\(line) isn't in \(text)")
        }
        XCTAssertTrue(text.hasSuffix("</nodus-answers>"), text)

        // Sent, it's answered: read-only, with what was sent.
        let answered = element("form-answered", in: app)
        XCTAssertTrue(answered.waitForExistence(timeout: 10), "not shown as answered")
        XCTAssertFalse(element("form-send", in: app).exists, "Send on an answered form")
        Thread.sleep(forTimeInterval: 1)
        // The list keeps its margin as Claude starts working: it was left
        // scrolled sideways once.
        let working = element("chat-working", in: app)
        XCTAssertTrue(working.waitForExistence(timeout: 10), "Claude isn't working")
        let margin = working.frame.minX - element("chat", in: app).frame.minX
        XCTAssertGreaterThanOrEqual(margin, 15, "the list moved sideways")
        Screenshots.take("form-answered", look: .light, in: self)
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

    /// Opens s-2's chat from Website.
    @MainActor
    private func open(in app: XCUIApplication) throws {
        Columns.showSidebar(app)
        let site = element("project-p-site", in: app)
        XCTAssertTrue(site.waitForExistence(timeout: 30), "no Website")
        site.tap()
        let row = element("session-s-2", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 20), "no s-2")
        row.tap()
        let heading = element("chat-title", in: app)
        XCTAssertTrue(heading.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(heading.label.hasPrefix("Refresh the landing page"), heading.label)
    }

    /// The `session:send` the spare had, once it has one.
    private func waitForSend(_ spare: String) throws -> [String: Any]? {
        var send: [String: Any]?
        _ = waitUntil(15) {
            send = (try? FakeMachine.calls(of: spare))?.last { $0["call"] as? String == "session:send" }?["args"]
                as? [String: Any]
            return send != nil
        }
        return send
    }

    @MainActor
    private func type(_ text: String, into field: XCUIElement, in app: XCUIApplication) {
        reveal(field, in: app)
        field.tap()
        XCTAssertTrue(waitUntil(5) { field.value(forKey: "hasKeyboardFocus") as? Bool ?? false }, "no keyboard")
        field.typeText(text)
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
