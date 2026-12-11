import XCTest

/// One line to start something (27 MOB-160…MOB-166), against the fake
/// machine, whose stand-in for Claude guesses the project a line names.
/// + opens the sheet; the chip follows the guess once the words settle;
/// Send starts the session on that project's machine, and its chat opens.
/// Change picks a project by hand, which stops the guessing; a line that
/// can't start stays, with the machine's reason; and words left in a closed
/// sheet are there when it opens again.
final class StartUITests: XCTestCase {
    private let words = "Fix the footer on the website"

    @MainActor func testOneLineStartsWhereClaudeGuessesInLight() throws { try startsWhereClaudeGuesses(.light) }
    @MainActor func testOneLineStartsWhereClaudeGuessesInDark() throws { try startsWhereClaudeGuesses(.dark) }

    /// Studio, a Mac, guesses Website from the words, and Send starts the
    /// session there, as floating capture would, then opens its chat.
    @MainActor
    private func startsWhereClaudeGuesses(_ look: Look) throws {
        continueAfterFailure = false
        let studio = try FakeMachine.spare()
        let app = launch([studio], look: look)
        let field = openSheet(app)
        let chip = element("start-chip", in: app)
        XCTAssertTrue(chip.label.hasPrefix("Starts in "), chip.label)

        type(words, into: field)
        XCTAssertTrue(
            waitUntil { chip.label == "Starts in Website · Change" && chip.value as? String == "p-site" },
            "no guess: \(chip.label)")
        XCTAssertEqual(element("start-why", in: app).label, "It names Website.")
        shoot("start-guessed", look: look, in: app)

        element("start-send", in: app).tap()
        let heading = element("chat-title", in: app)
        XCTAssertTrue(heading.waitForExistence(timeout: 20), "no chat")
        XCTAssertTrue(heading.label.hasPrefix(words), heading.label)
        XCTAssertTrue(waitUntil { !element("start-sheet", in: app).exists }, "the sheet stayed")
        let prompt = app.staticTexts.matching(NSPredicate(format: "label == %@", words)).firstMatch
        XCTAssertTrue(prompt.waitForExistence(timeout: 10), "the chat doesn't start with the words")
        Screenshots.turning("start-chat", look: look, in: self)

        // What Studio was asked: the guess over its projects, then the
        // session, in auto mode, with the words stuck on its card.
        let calls = try FakeMachine.calls(of: studio)
        let guesses = calls.filter { $0["call"] as? String == "capture:guess" }
        XCTAssertFalse(guesses.isEmpty, "no guess")
        let asked = guesses.last?["args"] as? [String: Any] ?? [:]
        XCTAssertEqual(asked["text"] as? String, words)
        let projects = asked["projects"] as? [[String: Any]] ?? []
        XCTAssertTrue(
            projects.contains { $0["id"] as? String == "p-site" && $0["machine"] as? String == "Studio" }, "\(projects)")
        let create = calls.first { $0["call"] as? String == "session:create" }?["args"] as? [String: Any] ?? [:]
        XCTAssertEqual(create["projectId"] as? String, "p-site")
        let opts = create["opts"] as? [String: Any] ?? [:]
        XCTAssertEqual(opts["initialPrompt"] as? String, words)
        XCTAssertEqual(opts["autoMode"] as? Bool, true)
        XCTAssertEqual(opts["expanded"] as? Bool, true)
        let note = calls.first { $0["call"] as? String == "board:save-note" }?["args"] as? [String: Any] ?? [:]
        XCTAssertEqual((note["note"] as? [String: Any])?["text"] as? String, words)
        XCTAssertEqual((note["note"] as? [String: Any])?["sessionId"] as? String, "fake-s-1")
    }

    /// MOB-163, MOB-165, MOB-166: Change lists both machines' projects and
    /// picks Box's API, so the words that name the website guess nothing.
    /// Box can't start it, so the sheet stays with the words and Box's
    /// reason; closed and opened again, the words are still there.
    @MainActor
    func testAPickedProjectThatCantStartKeepsTheWords() throws {
        continueAfterFailure = false
        let studio = try FakeMachine.spare()
        let box = try FakeMachine.spare(state: "box")
        let app = launch([studio, box], look: .dark)
        let field = openSheet(app)

        element("start-chip", in: app).tap()
        let api = element("start-project-p-api", in: app)
        XCTAssertTrue(api.waitForExistence(timeout: 10), "no picker")
        XCTAssertTrue(element("start-project-p-site", in: app).exists, "Studio's projects aren't listed")
        shoot("start-picker", look: .dark, in: app)
        api.tap()
        let chip = element("start-chip", in: app)
        XCTAssertTrue(waitUntil { chip.label == "Starts in API · Change" }, chip.label)

        let line = "Rate-limit the website export CANT-START"
        field.tap()
        type(line, into: field)
        // Longer than the guess waits: none is asked for.
        Thread.sleep(forTimeInterval: 2.5)
        XCTAssertEqual(chip.label, "Starts in API · Change")
        XCTAssertFalse(element("start-why", in: app).exists)

        element("start-send", in: app).tap()
        let problem = element("start-problem", in: app)
        XCTAssertTrue(problem.waitForExistence(timeout: 10), "nothing said")
        XCTAssertEqual(problem.label, "Claude Code isn’t installed on this machine. Install it and try again.")
        XCTAssertEqual(field.value as? String, line)
        shoot("start-cant", look: .dark, in: app)

        let all = try FakeMachine.calls(of: studio) + FakeMachine.calls(of: box)
        XCTAssertFalse(all.contains { $0["call"] as? String == "capture:guess" }, "it guessed a picked project")
        let creates = try FakeMachine.calls(of: box).filter { $0["call"] as? String == "session:create" }
        XCTAssertEqual(creates.count, 1)
        XCTAssertEqual((creates.first?["args"] as? [String: Any])?["projectId"] as? String, "p-api")
        XCTAssertFalse(try FakeMachine.calls(of: studio).contains { $0["call"] as? String == "session:create" })

        element("start-close", in: app).tap()
        XCTAssertTrue(waitUntil { !element("start-sheet", in: app).exists }, "the sheet stayed")
        let again = openSheet(app)
        XCTAssertEqual(again.value as? String, line)
        XCTAssertEqual(element("start-chip", in: app).label, "Starts in API · Change")
    }

    @MainActor
    private func launch(_ machines: [String], look: Look) -> XCUIApplication {
        // An iPad in landscape shows its sidebar, with the projects.
        if Columns.iPad {
            XCUIDevice.shared.orientation = .landscapeLeft
            addTeardownBlock { @MainActor in XCUIDevice.shared.orientation = .portrait }
        }
        let app = XCUIApplication()
        app.launchArguments =
            ["-NodusForgetMachines", "-NodusAppearance", look.rawValue]
            + machines.flatMap { ["-NodusDevMachine", $0] }
        app.launch()
        return app
    }

    /// + once the machines have answered, and the sheet's field.
    @MainActor
    private func openSheet(_ app: XCUIApplication) -> XCUIElement {
        let start = app.buttons["start"]
        XCTAssertTrue(start.waitForExistence(timeout: 30), "no +")
        XCTAssertTrue(waitUntil(30) { start.isEnabled }, "+ is off")
        start.tap()
        let field = element("start-field", in: app)
        XCTAssertTrue(field.waitForExistence(timeout: 10), "no sheet")
        XCTAssertTrue(waitUntil { field.value(forKey: "hasKeyboardFocus") as? Bool ?? false }, "no keyboard")
        let chip = element("start-chip", in: app)
        XCTAssertTrue(waitUntil(30) { !(chip.value as? String ?? "").isEmpty }, "no project: \(chip.label)")
        return field
    }

    /// Types `text` at the end of the field. A loaded simulator's keyboard
    /// drops keys, so what didn't come out as typed is deleted and typed
    /// again, a word at a time.
    @MainActor
    private func type(_ text: String, into field: XCUIElement) {
        let wanted = typed(field) + text
        field.typeText(text)
        for _ in 0..<40 {
            let now = settled(field)
            if now == wanted {
                return
            }
            let common = zip(now, wanted).prefix { $0 == $1 }.count
            if now.count > common {
                field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: now.count - common))
            } else {
                let rest = wanted.dropFirst(common)
                let word = rest.firstIndex(of: " ").map { rest[...$0] } ?? rest
                field.typeText(String(word))
            }
        }
        XCTAssertEqual(typed(field), wanted, "the keyboard lost keys")
    }

    /// What's in the field once it stops changing: keys come late under load.
    @MainActor
    private func settled(_ field: XCUIElement) -> String {
        var last = typed(field)
        for _ in 0..<10 {
            Thread.sleep(forTimeInterval: 0.3)
            let now = typed(field)
            if now == last {
                return now
            }
            last = now
        }
        return last
    }

    /// The field's words: an empty field's value is its placeholder.
    @MainActor
    private func typed(_ field: XCUIElement) -> String {
        let value = field.value as? String ?? ""
        return value == field.placeholderValue ? "" : value
    }

    @MainActor
    private func shoot(_ name: String, look: Look, in app: XCUIApplication) {
        Screenshots.take(name, look: look, in: self)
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
