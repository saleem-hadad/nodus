import XCTest

/// Replying to a session (27 MOB-125…MOB-131), against a spare fake machine
/// of its own, which keeps the session's queue and turn as a Mac does and
/// records every call it gets. s-5 isn't running, and its last turn ended
/// on an error Claude can carry on past. Screenshots in light and dark.
final class ReplyUITests: XCTestCase {
    @MainActor func testReplyingInLight() throws { try replying(.light) }
    @MainActor func testReplyingInDark() throws { try replying(.dark) }

    /// Sends, queues while Claude works, sends one now, edits one, removes
    /// one, stops Claude and carries on past the error; then the calls the
    /// machine had are those, in that order.
    @MainActor
    private func replying(_ look: Look) throws {
        continueAfterFailure = false
        if Columns.iPad {
            XCUIDevice.shared.orientation = .landscapeLeft
        }
        defer { XCUIDevice.shared.orientation = .portrait }
        let spare = try FakeMachine.spare()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", spare, "-NodusAppearance", look.rawValue]
        app.launch()
        try open("session-s-5", titled: "Tidy the README", in: app)

        // Not running: Send resumes it (CHAT-020), and the error the last
        // turn ended on has Continue (MOB-131).
        let field = element("chat-field", in: app)
        XCTAssertTrue(field.waitForExistence(timeout: 10), "no composer")
        XCTAssertTrue(waitUntil { field.placeholderValue == "Message Claude to resume this session…" },
            field.placeholderValue ?? "no placeholder")
        let carryOn = element("chat-error-continue", in: app)
        XCTAssertTrue(carryOn.waitForExistence(timeout: 20), "no Continue")
        let send = element("chat-send", in: app)
        XCTAssertFalse(send.isEnabled, "Send with nothing to send")
        shoot("reply-continue", look: look, in: app)

        // Send: typed in at Claude's prompt, and Claude works.
        type("Add a line about running the tests", into: field)
        XCTAssertTrue(send.isEnabled)
        XCTAssertEqual(send.label, "Send")
        send.tap()
        let stop = element("chat-stop", in: app)
        XCTAssertTrue(stop.waitForExistence(timeout: 10), "no stop button while Claude works")
        XCTAssertTrue(waitUntil { !carryOn.exists }, "Continue while Claude works")
        XCTAssertTrue(waitUntil { field.placeholderValue == "Queue a message for when Claude is done…" },
            field.placeholderValue ?? "no placeholder")
        XCTAssertEqual(field.value as? String ?? "", "", "the field kept the words")

        // While it works, Send queues (MOB-126, MOB-127).
        type("Then check the links", into: field)
        XCTAssertFalse(stop.exists, "stop while there are words to queue")
        XCTAssertEqual(send.label, "Queue")
        send.tap()
        let first = element("chat-q-fake-q-1", in: app)
        XCTAssertTrue(first.waitForExistence(timeout: 10), "nothing queued")
        XCTAssertEqual(first.label, "Then check the links")
        type("And the badges", into: field)
        send.tap()
        let second = element("chat-q-fake-q-2", in: app)
        XCTAssertTrue(second.waitForExistence(timeout: 10), "the second wasn't queued")
        let head = element("chat-queue-head", in: app)
        XCTAssertTrue(head.label.contains("Queued · 2"), head.label)
        XCTAssertTrue(head.label.contains("sent one at a time, as each turn ends"), head.label)
        XCTAssertTrue(element("chat-q-now-fake-q-2", in: app).exists, "no Send now while Claude works")
        XCTAssertTrue(stop.waitForExistence(timeout: 5), "no stop button with the field empty")
        shoot("reply-queue", look: look, in: app)

        // Send now: out of the queue, and in the box as sent until Claude
        // takes it (CHAT-049, CHAT-052).
        element("chat-q-now-fake-q-1", in: app).tap()
        XCTAssertTrue(waitUntil { !first.exists }, "it stayed queued")
        let sent = element("chat-sent", in: app)
        XCTAssertTrue(sent.waitForExistence(timeout: 10), "not shown as sent")
        XCTAssertTrue(sent.label.contains("Then check the links"), sent.label)
        XCTAssertTrue(sent.label.contains("Sent · at Claude’s next step"), sent.label)
        shoot("reply-sent-now", look: look, in: app)

        // Edit: back into the field and out of the queue; queued again,
        // then removed.
        element("chat-q-edit-fake-q-2", in: app).tap()
        XCTAssertTrue(waitUntil { !second.exists }, "it stayed queued")
        XCTAssertTrue(waitUntil { field.value as? String == "And the badges" }, String(describing: field.value))
        send.tap()
        let third = element("chat-q-fake-q-3", in: app)
        XCTAssertTrue(third.waitForExistence(timeout: 10), "not queued again")
        element("chat-q-x-fake-q-3", in: app).tap()
        XCTAssertTrue(waitUntil { !third.exists }, "it wasn't removed")
        XCTAssertTrue(element("chat-queue-head", in: app).label.hasPrefix("Sent"), "the box's head")

        // Stop: Esc, and Claude's turn ends; the error row offers Continue
        // again, which goes as typed words do.
        stop.tap()
        XCTAssertTrue(waitUntil { !stop.exists }, "still working")
        XCTAssertTrue(carryOn.waitForExistence(timeout: 10), "no Continue once Claude stopped")
        XCTAssertTrue(waitUntil { field.placeholderValue == "Message Claude…" },
            field.placeholderValue ?? "no placeholder")
        carryOn.tap()
        XCTAssertTrue(waitUntil { !carryOn.exists || stop.exists }, "Continue stayed")

        let calls = try waitForCalls(spare, count: 10)
        let expected: [(String, [String: Any])] = [
            ("session:send", ["projectId": "p-shop", "sessionId": "s-5", "text": "Add a line about running the tests"]),
            ("session:enqueue", ["sessionId": "s-5", "text": "Then check the links"]),
            ("session:enqueue", ["sessionId": "s-5", "text": "And the badges"]),
            ("session:set-queue", ["sessionId": "s-5", "items": ["fake-q-2"]]),
            ("session:send", ["projectId": "p-shop", "sessionId": "s-5", "text": "Then check the links"]),
            ("session:set-queue", ["sessionId": "s-5", "items": [String]()]),
            ("session:enqueue", ["sessionId": "s-5", "text": "And the badges"]),
            ("session:set-queue", ["sessionId": "s-5", "items": [String]()]),
            ("session:write", ["sessionId": "s-5", "data": "\u{1b}"]),
            ("session:send", ["projectId": "p-shop", "sessionId": "s-5", "text": "Continue."]),
        ]
        XCTAssertEqual(calls.count, expected.count, "\(calls)")
        for (call, (name, args)) in zip(calls, expected) {
            XCTAssertEqual(call["call"] as? String, name, "\(calls)")
            let given = call["args"] as? [String: Any] ?? [:]
            for (key, value) in args {
                if let ids = value as? [String] {
                    let items = given[key] as? [[String: Any]] ?? []
                    XCTAssertEqual(items.compactMap { $0["id"] as? String }, ids, "\(name) \(key): \(given)")
                } else {
                    XCTAssertEqual(given[key] as? String, value as? String, "\(name) \(key): \(given)")
                }
            }
        }
    }

    /// A machine that's away opens its chats read-only, with no composer
    /// (MOB-132).
    @MainActor
    func testNoComposerWhileTheMachineIsAway() throws {
        continueAfterFailure = false
        if Columns.iPad {
            XCUIDevice.shared.orientation = .landscapeLeft
        }
        defer { XCUIDevice.shared.orientation = .portrait }
        let spare = try FakeMachine.spare()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", spare]
        app.launch()
        try open("session-s-1", titled: "Fix the checkout total", in: app)
        let field = element("chat-field", in: app)
        XCTAssertTrue(field.waitForExistence(timeout: 10), "no composer")
        // s-1's queue, as the machine has it.
        XCTAssertTrue(element("chat-q-q-1", in: app).waitForExistence(timeout: 10), "no queue")
        try FakeMachine.stop(spare)
        XCTAssertTrue(waitUntil(20) { !field.exists }, "a composer on a machine that's away")
    }

    /// Opens a session's chat from its project, Shop.
    @MainActor
    private func open(_ session: String, titled title: String, in app: XCUIApplication) throws {
        Columns.showSidebar(app)
        let shop = element("project-p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30))
        shop.tap()
        let row = element(session, in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 20), "no \(session)")
        row.tap()
        let heading = element("chat-title", in: app)
        XCTAssertTrue(heading.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(heading.label.hasPrefix(title), heading.label)
    }

    /// A screenshot. An iPad's keyboard is put away first, by a tap on the
    /// chat's working line, just above the composer, as it covers most of
    /// the chat beside the list.
    @MainActor
    private func shoot(_ name: String, look: Look, in app: XCUIApplication) {
        let field = element("chat-field", in: app)
        if Columns.iPad, typing(in: field) {
            element("chat-working", in: app).tap()
            XCTAssertTrue(waitUntil(5) { !typing(in: field) }, "a tap on the chat left the keyboard up")
        }
        Screenshots.take(name, look: look, in: self)
    }

    /// The field has the keyboard.
    @MainActor
    private func typing(in field: XCUIElement) -> Bool {
        field.value(forKey: "hasKeyboardFocus") as? Bool ?? false
    }

    /// The calls the spare had that send a session something, once there
    /// are `count` of them.
    private func waitForCalls(_ spare: String, count: Int) throws -> [[String: Any]] {
        let replies = ["session:send", "session:enqueue", "session:set-queue", "session:write"]
        var calls: [[String: Any]] = []
        _ = waitUntil {
            calls = (try? FakeMachine.calls(of: spare))?.filter { replies.contains($0["call"] as? String ?? "") } ?? []
            return calls.count >= count
        }
        return calls
    }

    @MainActor
    private func type(_ text: String, into field: XCUIElement) {
        if !typing(in: field) {
            field.tap()
        }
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
