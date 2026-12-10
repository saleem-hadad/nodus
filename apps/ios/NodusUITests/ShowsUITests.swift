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
        clearOfTheBar(dusk, in: app)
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
        let header = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'chat-form-'"))
            .firstMatch
        XCTAssertTrue(waitUntil { header.label.contains("Answered") }, "not shown as answered: \(header.label)")
        XCTAssertTrue(header.label.contains("Pick the hero image"), header.label)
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

    @MainActor func testTheVisualInLight() throws { try visual(.light) }
    @MainActor func testTheVisualInDark() throws { try visual(.dark) }

    /// MOB-141: s-2's visual, natively: its stat tiles, its stacked bars in
    /// Swift Charts and its table.
    @MainActor
    private func visual(_ look: Look) throws {
        continueAfterFailure = false
        let app = launch(try FakeMachine.url(), look: look)
        try open(in: app)
        let title = element("visual-title", in: app)
        XCTAssertTrue(title.waitForExistence(timeout: 20), "no visual")
        XCTAssertEqual(title.label, "Landing page this week")
        // The chat opens at its newest row; the visual is near its start.
        bringToTop(title, in: app)
        let tile = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS '12,560'")).firstMatch
        XCTAssertTrue(tile.waitForExistence(timeout: 5), "no stat tile")
        XCTAssertTrue(app.staticTexts["Visits by day"].exists, "no chart")
        XCTAssertTrue(app.staticTexts["Top pages"].exists, "no table")
        XCTAssertTrue(app.staticTexts["7120"].exists, "the table's numbers")
        Screenshots.turning("visual", look: look, in: self) { _ in
            bringToTop(title, in: app)
        }
    }

    @MainActor func testThePageInLight() throws { try page(.light, submit: true) }
    @MainActor func testThePageInDark() throws { try page(.dark, submit: false) }

    /// MOB-142, MOB-143: the page card opens the page full screen, loaded
    /// from the machine with the board's theme, and the page's
    /// `nodus.submit` reaches the machine as `views:call`'s `submit`
    /// (CHAT-031).
    @MainActor
    private func page(_ look: Look, submit: Bool) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = launch(spare, look: look)
        try open(in: app)
        let card = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'chat-page-'"))
            .firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 20), "no page card")
        reveal(card, in: app)
        XCTAssertTrue(card.label.contains("Hero options"), card.label)
        card.tap()

        let pick = app.webViews.buttons["Pick Dusk"]
        XCTAssertTrue(pick.waitForExistence(timeout: 30), "the page didn't load: \(app.webViews.debugDescription)")
        XCTAssertTrue(app.webViews.staticTexts["Hero options"].exists, "the page's heading")
        // The page covers the window, so its own ground says the look: the
        // board's theme.css, white or the dark theme's raised surface.
        let ground: (UInt8, UInt8, UInt8) = look == .dark ? (42, 42, 45) : (255, 255, 255)
        XCTAssertTrue(waitUntil { Look.background() == ground }, "the page's ground is \(Look.background())")
        Thread.sleep(forTimeInterval: 1)
        Screenshots.take("page", look: look, in: self)
        guard submit else { return }

        XCTAssertTrue(pick.waitForExistence(timeout: 10))
        pick.tap()
        let sent = app.webViews.staticTexts["Sent to Claude: Dusk"]
        XCTAssertTrue(sent.waitForExistence(timeout: 15), "the page didn't hear back")
        let calls = try FakeMachine.calls(of: spare).filter { $0["call"] as? String == "views:call" }
        let args = try XCTUnwrap(calls.last?["args"] as? [String: Any], "no views:call: \(calls)")
        XCTAssertEqual(args["method"] as? String, "submit")
        XCTAssertEqual(args["viewId"] as? String, "6f1c2a9e-3b4d-4e8f-9a7c-2d5e8b1f0c34")
        XCTAssertEqual(args["projectId"] as? String, "p-site")
        let answers = (args["args"] as? [String: Any])?["answers"] as? [String: Any]
        XCTAssertEqual(answers?["hero"] as? String, "Dusk", "\(args)")
        Screenshots.take("page-submitted", look: look, in: self)

        element("page-done", in: app).tap()
        XCTAssertTrue(waitUntil { !app.webViews.firstMatch.exists }, "Done left the page up")
    }

    /// Scrolls the chat to its start, then drags `element` up to just under
    /// the navigation bar, held so nothing glides on.
    @MainActor
    private func bringToTop(_ target: XCUIElement, in app: XCUIApplication) {
        // On the chat itself: an iPad's middle column is the sessions list.
        let chat = element("chat", in: app)
        for _ in 0..<4 {
            chat.swipeDown(velocity: .fast)
        }
        Thread.sleep(forTimeInterval: 1)
        let rise = target.frame.minY - chat.frame.minY - 120
        guard rise > 10 else { return }
        let from = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.8))
        let to = from.withOffset(CGVector(dx: 0, dy: -rise))
        from.press(forDuration: 0.1, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0.5)
        Thread.sleep(forTimeInterval: 0.5)
    }

    /// Drags the chat down until `target` is clear of the navigation bar.
    /// The chat opens at its newest row, which on a shorter iPhone leaves
    /// the form's first choices under the bar: they count as hittable
    /// there, but a tap lands on the bar.
    @MainActor
    private func clearOfTheBar(_ target: XCUIElement, in app: XCUIApplication) {
        let chat = element("chat", in: app)
        let bar = app.navigationBars.firstMatch
        for _ in 0..<3 {
            let top = (bar.exists ? bar.frame.maxY : chat.frame.minY) + 40
            let drop = min(top - target.frame.minY, chat.frame.height * 0.6)
            guard drop > 10 else { return }
            let from = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
            let to = from.withOffset(CGVector(dx: 0, dy: drop))
            from.press(forDuration: 0.1, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0.5)
            Thread.sleep(forTimeInterval: 0.5)
        }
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
        XCTAssertTrue(site.waitForExistence(timeout: 45), "no Website")
        site.tap()
        let row = element("session-s-2", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 45), "no s-2")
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
