import XCTest

/// A session's chat (27 MOB-120…MOB-124), read from the fake machine: the
/// fixtures' long s-3, with tool cards, a form and its answers, an error
/// row and a call still running. It follows the newest row, loads earlier
/// rows, and has a button back to the newest. Screenshots in light and
/// dark, and on an iPad in portrait and landscape.
final class ChatUITests: XCTestCase {
    @MainActor func testALongChatInLight() throws { try aLongChat(.light) }
    @MainActor func testALongChatInDark() throws { try aLongChat(.dark) }

    @MainActor
    private func aLongChat(_ look: Look) throws {
        continueAfterFailure = false
        let app = try launch(look)

        // A row of Working now opens its session's chat (MOB-109, MOB-120).
        let row = element("working-s-3", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 30), "nothing working")
        row.tap()
        let title = element("chat-title", in: app)
        XCTAssertTrue(title.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(title.label.hasPrefix("Move the totals into one place"), title.label)

        // The newest rows, at the foot: the tests passing, the linter still
        // running, and Claude at work under them (MOB-124).
        let chat = app.scrollViews["chat"]
        XCTAssertTrue(chat.waitForExistence(timeout: 10))
        let working = element("chat-working", in: app)
        XCTAssertTrue(working.waitForExistence(timeout: 20), "no working line")
        XCTAssertTrue(working.label.contains("Running npm run lint"), working.label)
        let lint = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Bash, npm run lint, running'")).firstMatch
        XCTAssertTrue(lint.exists, "the running call")
        // The API error the turn ended on, its `API Error: ` taken off
        // (CHAT-053), and the Continue that carried on.
        let error = starting("chat-error-", in: app)
        XCTAssertTrue(error.exists, "no error row")
        XCTAssertTrue(error.label.hasPrefix("529 Overloaded."), error.label)
        XCTAssertFalse(element("chat-to-newest", in: app).exists, "at the foot, no button back")
        let calls = FakeMachine.calls()
        XCTAssertTrue(calls.contains("\"session:chat\""), calls)
        Screenshots.turning("chat-newest", look: look, in: self) { _ in
            toTheFoot(app)
        }

        // Scrolled up: the round button back to the newest rises (MOB-122);
        // then the form, its answers' card under it, and the edits' card.
        chat.swipeDown(velocity: .slow)
        let toNewest = element("chat-to-newest", in: app)
        XCTAssertTrue(toNewest.waitForExistence(timeout: 5), "no button back to the newest")
        let form = starting("chat-form-", in: app)
        scroll(until: form, in: chat)
        XCTAssertTrue(form.label.contains("Where the rounding goes"), form.label)
        XCTAssertTrue(form.label.contains("Answered"), form.label)
        let answers = starting("chat-answers-", in: app)
        XCTAssertTrue(answers.exists, "no answers")
        XCTAssertTrue(answers.label.contains("Where the rounding goes"), answers.label)
        XCTAssertTrue(answers.label.contains("Round where?: Once, on the order total"), answers.label)
        XCTAssertLessThan(form.frame.minY, answers.frame.minY)
        Screenshots.turning("chat-answers", look: look, in: self) { _ in
            scroll(until: form, in: chat)
        }

        // The button goes back to the newest row, and follows it again. An
        // iPad turned back to portrait can be at the foot already.
        if !toNewest.exists {
            chat.swipeDown(velocity: .slow)
        }
        XCTAssertTrue(toNewest.waitForExistence(timeout: 5), "no button back to the newest")
        toNewest.tap()
        XCTAssertTrue(waitUntil { working.isHittable }, "not back at the newest")
        XCTAssertTrue(waitUntil { !toNewest.exists }, "the button stayed")

        // At the top, Load earlier shows the rows before (CHAT-002).
        let earlier = element("chat-load-earlier", in: app)
        scroll(until: earlier, in: chat, swipes: 20)
        // A tap while the list still glides only stops it, and one under the
        // navigation bar's glass goes to the bar: the list goes right to its
        // top and is still first, and it's tapped again if nothing loaded.
        for _ in 0..<3 where earlier.exists {
            chat.swipeDown(velocity: .slow)
            settle(earlier)
            earlier.tap()
            _ = waitUntil(3) { !earlier.exists }
        }
        XCTAssertFalse(earlier.exists, "Load earlier didn't load")
        let first = element("chat-user-l-1", in: app)
        scroll(until: first, in: chat, swipes: 20)
        XCTAssertTrue(first.label.contains("Get the shop running on my Mac first"), first.label)
        XCTAssertFalse(earlier.exists, "every row is shown, so nothing more to load")
        Screenshots.turning("chat-earlier", look: look, in: self) { _ in
            scroll(until: first, in: chat, swipes: 20)
        }

        // Claude's Markdown: a heading, a numbered list, code and a table.
        let heading = app.staticTexts["How a total is worked out"]
        for _ in 0..<12 where !(heading.exists && heading.isHittable) {
            chat.swipeUp(velocity: .slow)
        }
        XCTAssertTrue(heading.isHittable, "no heading")
        Screenshots.turning("chat-markdown", look: look, in: self) { _ in
            for _ in 0..<12 where !(heading.exists && heading.isHittable) {
                chat.swipeUp(velocity: .slow)
            }
        }
    }

    /// MOB-116, MOB-120: a session in a project's Sessions opens its chat;
    /// on an iPhone, Back goes to the project, and on an iPad the chat sits
    /// beside it. A short chat: the user's bubble, Claude's words under its
    /// name, and the tool call its result finished.
    @MainActor
    func testASessionOpensFromItsProject() throws {
        continueAfterFailure = false
        // An iPad in landscape shows all three columns, with no sidebar
        // over the list to put away first.
        if Columns.iPad {
            XCUIDevice.shared.orientation = .landscapeLeft
        }
        defer { XCUIDevice.shared.orientation = .portrait }
        let app = try launch(nil)
        Columns.showSidebar(app)
        let shop = element("project-p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30))
        shop.tap()
        let session = element("session-s-1", in: app)
        XCTAssertTrue(session.waitForExistence(timeout: 20))
        session.tap()

        let title = element("chat-title", in: app)
        XCTAssertTrue(title.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(title.label.hasPrefix("Fix the checkout total"), title.label)
        let user = element("chat-user-u-1", in: app)
        XCTAssertTrue(user.waitForExistence(timeout: 20), "no bubble")
        XCTAssertTrue(user.label.contains("The checkout total is a cent off sometimes"), user.label)
        XCTAssertTrue(element("chat-words-a-1:0:0", in: app).exists, "no words")
        XCTAssertTrue(element("chat-tools-toolu_01", in: app).exists, "no tool card")
        XCTAssertTrue(app.staticTexts["Claude"].exists, "no Claude at the head of its reply")
        // s-1 waits on the user.
        let waiting = element("chat-working", in: app)
        XCTAssertTrue(waiting.waitForExistence(timeout: 10))
        XCTAssertEqual(waiting.label, "Claude needs you")

        if Columns.iPad {
            XCTAssertTrue(element("project-tabs", in: app).exists, "the project went")
        } else {
            app.navigationBars.buttons.firstMatch.tap()
            XCTAssertTrue(app.navigationBars["Shop"].waitForExistence(timeout: 10), "Back didn't go to Shop")
        }
    }

    /// Starts the app on a spare fake machine of its own.
    @MainActor
    private func launch(_ look: Look?) throws -> XCUIApplication {
        let spare = try FakeMachine.spare()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", spare]
        if let look {
            app.launchArguments += ["-NodusAppearance", look.rawValue]
        }
        app.launch()
        return app
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    @MainActor
    private func starting(_ prefix: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix)).firstMatch
    }

    /// Scrolls the chat, as a person would, until `element` is on screen:
    /// up to older rows, or back down when it's below.
    @MainActor
    private func scroll(until element: XCUIElement, in chat: XCUIElement, swipes: Int = 8, line: UInt = #line) {
        for _ in 0..<swipes {
            if element.exists, element.isHittable {
                return
            }
            if element.exists, element.frame.minY > chat.frame.maxY {
                chat.swipeUp(velocity: .slow)
            } else {
                chat.swipeDown(velocity: .slow)
            }
        }
        XCTAssertTrue(element.exists && element.isHittable, "never scrolled to \(element.description)", line: line)
    }

    /// Waits until `element` stops moving, as a list stops gliding.
    @MainActor
    private func settle(_ element: XCUIElement) {
        var last = element.frame
        for _ in 0..<15 {
            Thread.sleep(forTimeInterval: 0.2)
            let now = element.frame
            if now == last {
                return
            }
            last = now
        }
    }

    /// Back at the newest row, by the button when it's up.
    @MainActor
    private func toTheFoot(_ app: XCUIApplication) {
        let button = element("chat-to-newest", in: app)
        if button.exists {
            button.tap()
            _ = waitUntil { !button.exists }
        }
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
