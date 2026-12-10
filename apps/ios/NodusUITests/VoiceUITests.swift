import XCTest

/// The composer's mic (27 MOB-129, MOB-130), with a canned microphone
/// (`-NodusCannedMic`, half a second of silence) and the fake machine's
/// canned transcription: the words go into the field at the caret. Where
/// no Mac can be reached, the Mac has no key, or the microphone isn't
/// allowed, it says so plainly.
final class VoiceUITests: XCTestCase {
    private let words = "Round the total once, at the end"

    @MainActor func testWordsGoInAtTheCaretInLight() throws { try wordsGoInAtTheCaret(.light) }
    @MainActor func testWordsGoInAtTheCaretInDark() throws { try wordsGoInAtTheCaret(.dark) }

    /// A tap records, a tap again sends it to the Mac, Studio, whose words
    /// go in after what was typed, with the caret after them.
    @MainActor
    private func wordsGoInAtTheCaret(_ look: Look) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = launch(spare, look: look)
        try open("p-shop", "session-s-5", titled: "Tidy the README", in: app)

        let field = element("chat-field", in: app)
        XCTAssertTrue(field.waitForExistence(timeout: 10), "no composer")
        field.tap()
        field.typeText("Fix it:")
        let mic = element("chat-mic", in: app)
        XCTAssertEqual(mic.label, "Speak")
        mic.tap()
        XCTAssertTrue(waitUntil { mic.value as? String == "recording" }, "not recording: \(String(describing: mic.value))")
        XCTAssertEqual(mic.label, "Stop and put the words in")
        shoot("voice-recording", look: look, in: app)

        mic.tap()
        XCTAssertTrue(waitUntil { field.value as? String == "Fix it: \(words)" }, String(describing: field.value))
        XCTAssertTrue(waitUntil { mic.label == "Speak" }, "still busy: \(mic.label)")
        // The caret follows the words: the field kept the keyboard.
        XCTAssertTrue(field.value(forKey: "hasKeyboardFocus") as? Bool ?? false, "the field lost the keyboard")
        field.typeText(", please")
        XCTAssertEqual(field.value as? String, "Fix it: \(words), please")
        shoot("voice-words", look: look, in: app)

        // What the Mac was sent: an m4a, with the session's project, the
        // Mac's own, to hint the words.
        let calls = try FakeMachine.calls(of: spare).filter { $0["call"] as? String == "voice:transcribe" }
        XCTAssertEqual(calls.count, 1, "\(calls)")
        let args = calls.first?["args"] as? [String: Any] ?? [:]
        XCTAssertEqual(args["mimeType"] as? String, "audio/mp4")
        XCTAssertEqual(args["projectId"] as? String, "p-shop")
        let audio = Data(base64Encoded: args["audio"] as? String ?? "") ?? Data()
        XCTAssertGreaterThan(audio.count, 100)
        XCTAssertEqual(String(decoding: audio.dropFirst(4).prefix(4), as: UTF8.self), "ftyp", "not an m4a")
    }

    /// MOB-130: Box is a server, and no Mac can be reached, so the mic
    /// records nothing and says why.
    @MainActor
    func testNoMacToTranscribe() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "box")
        let app = launch(spare, look: .light)
        try open("p-api", "session-s-x1", titled: "Rate-limit the export endpoint", in: app)
        let mic = element("chat-mic", in: app)
        XCTAssertTrue(mic.waitForExistence(timeout: 10), "no mic")
        mic.tap()
        let problem = element("chat-mic-problem", in: app)
        XCTAssertTrue(problem.waitForExistence(timeout: 10), "nothing said")
        XCTAssertEqual(problem.label, "Voice goes through your Mac, and it can’t be reached.")
        XCTAssertEqual(mic.label, "Speak", "it recorded")
        XCTAssertFalse(element("chat-mic-settings", in: app).exists)
        shoot("voice-no-mac", look: .light, in: app)
        let calls = try FakeMachine.calls(of: spare)
        XCTAssertFalse(calls.contains { $0["call"] as? String == "voice:transcribe" }, "a server was asked")
    }

    /// MOB-130: a Mac with no key says so in VOICE-011's words, and nothing
    /// goes into the field.
    @MainActor
    func testAMacWithNoKey() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "nokey")
        let app = launch(spare, look: .light)
        try open("p-shop", "session-s-5", titled: "Tidy the README", in: app)
        let mic = element("chat-mic", in: app)
        XCTAssertTrue(mic.waitForExistence(timeout: 10), "no mic")
        mic.tap()
        XCTAssertTrue(waitUntil { mic.value as? String == "recording" }, "not recording")
        mic.tap()
        let problem = element("chat-mic-problem", in: app)
        XCTAssertTrue(problem.waitForExistence(timeout: 10), "nothing said")
        XCTAssertEqual(problem.label, "Add an xAI API key in Settings to speak prompts.")
        XCTAssertEqual(element("chat-field", in: app).value as? String ?? "", "")
    }

    /// MOB-130: a microphone that isn't allowed says where to allow it.
    @MainActor
    func testAMicrophoneNotAllowed() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = launch(spare, look: .dark, mic: "denied")
        try open("p-shop", "session-s-5", titled: "Tidy the README", in: app)
        let mic = element("chat-mic", in: app)
        XCTAssertTrue(mic.waitForExistence(timeout: 10), "no mic")
        mic.tap()
        let problem = element("chat-mic-problem", in: app)
        XCTAssertTrue(problem.waitForExistence(timeout: 10), "nothing said")
        XCTAssertEqual(problem.label, "Allow the microphone for Nodus in Settings.")
        XCTAssertTrue(element("chat-mic-settings", in: app).exists, "no Open Settings")
        shoot("voice-not-allowed", look: .dark, in: app)
    }

    @MainActor
    private func launch(_ machine: String, look: Look, mic: String? = nil) -> XCUIApplication {
        if Columns.iPad {
            XCUIDevice.shared.orientation = .landscapeLeft
            addTeardownBlock { @MainActor in XCUIDevice.shared.orientation = .portrait }
        }
        let app = XCUIApplication()
        app.launchArguments = [
            "-NodusForgetMachines", "-NodusDevMachine", machine, "-NodusAppearance", look.rawValue, "-NodusCannedMic",
        ] + (mic.map { [$0] } ?? [])
        app.launch()
        return app
    }

    /// Opens a session's chat from its project.
    @MainActor
    private func open(_ project: String, _ session: String, titled title: String, in app: XCUIApplication) throws {
        Columns.showSidebar(app)
        let row = element("project-\(project)", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 30), "no \(project)")
        row.tap()
        let card = element(session, in: app)
        XCTAssertTrue(card.waitForExistence(timeout: 20), "no \(session)")
        card.tap()
        let heading = element("chat-title", in: app)
        XCTAssertTrue(heading.waitForExistence(timeout: 10), "no chat")
        XCTAssertTrue(heading.label.hasPrefix(title), heading.label)
    }

    /// A screenshot, the keyboard left up: a tap to put it away would move
    /// the caret the test follows.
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
