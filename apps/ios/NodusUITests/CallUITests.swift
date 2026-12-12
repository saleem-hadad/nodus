import XCTest

/// A server board's call (27 MOB-240…MOB-252), on Box's API board, whose
/// call has Sam and Ana in it, against the fake machine's call (S19). The
/// phone's audio is stood in for (`-NodusCannedCall`): a voice that talks
/// all along, so the call sends while it's unmuted. Each test has a spare
/// fake machine of its own.
final class CallUITests: XCTestCase {
    /// MOB-241, MOB-242, MOB-246, MOB-247: the bar says who's in, Join gets
    /// the phone in muted, sending nothing until it's unmuted, Mute stops
    /// it again, and Leave takes it out.
    @MainActor
    func testJoinMuteAndLeave() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "box")
        let app = try open(on: spare, look: .light)

        // Who's in, in the order they joined; Ana's on another board.
        let bar = element("call-join-bar", in: app)
        XCTAssertTrue(bar.waitForExistence(timeout: 20), "no call bar on API")
        XCTAssertEqual(element("call-person-sam", in: app).label, "sam")
        XCTAssertEqual(element("call-person-ana", in: app).label, "ana, on another board")
        XCTAssertLessThan(
            element("call-person-sam", in: app).frame.minX, element("call-person-ana", in: app).frame.minX)

        // Join: in, muted, on every screen.
        element("call-join", in: app).tap()
        let me = element("call-person-me", in: app)
        XCTAssertTrue(me.waitForExistence(timeout: 20), "the phone never got in")
        XCTAssertTrue(element("call-bar", in: app).exists)
        XCTAssertFalse(bar.exists, "Join still showed once in")
        XCTAssertEqual(element("call-status", in: app).label, "You’re muted")
        XCTAssertEqual(element("call-mute", in: app).label, "Unmute")
        XCTAssertEqual(try controls(of: spare), [#"call:join {"project":"p-api"}"#])
        Thread.sleep(forTimeInterval: 1.5)
        XCTAssertEqual(try FakeMachine.callFrames(of: spare), 0, "a muted phone sent audio")

        // Unmuted, its talking reaches the machine.
        element("call-mute", in: app).tap()
        XCTAssertTrue(waitUntil { self.label("call-mute", in: app) == "Mute" }, "never unmuted")
        XCTAssertEqual(element("call-status", in: app).label, "3 in the call")
        XCTAssertTrue(waitUntil(timeout: 20) { ((try? FakeMachine.callFrames(of: spare)) ?? 0) >= 20 }, "no audio came")

        // Muted again: what was on its way arrives, then nothing more.
        element("call-mute", in: app).tap()
        XCTAssertTrue(waitUntil { self.label("call-status", in: app) == "You’re muted" }, "never muted again")
        var sent = try FakeMachine.callFrames(of: spare)
        XCTAssertTrue(
            waitUntil(timeout: 20) {
                Thread.sleep(forTimeInterval: 0.7)
                let now = (try? FakeMachine.callFrames(of: spare)) ?? 0
                defer { sent = now }
                return now == sent
            }, "the muted phone kept sending")
        Thread.sleep(forTimeInterval: 1.5)
        XCTAssertEqual(try FakeMachine.callFrames(of: spare), sent, "the muted phone kept sending")

        // Leave: out, and the bar offers Join again.
        element("call-leave", in: app).tap()
        XCTAssertTrue(bar.waitForExistence(timeout: 10), "no Join after Leave")
        XCTAssertFalse(element("call-bar", in: app).exists)
        XCTAssertFalse(me.exists)
        XCTAssertTrue(waitUntil { (try? self.controls(of: spare))?.last == "call:leave {}" }, "the machine never heard Leave")
    }

    /// MOB-252: without the microphone, the phone joins to listen; the bar
    /// says how to allow it, and it can't unmute.
    @MainActor
    func testWithoutTheMicrophone() throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "box")
        let app = try open(on: spare, look: .light, microphone: false)
        XCTAssertTrue(element("call-join", in: app).waitForExistence(timeout: 20), "no Join")
        element("call-join", in: app).tap()
        XCTAssertTrue(element("call-person-me", in: app).waitForExistence(timeout: 20), "the phone never got in")
        XCTAssertEqual(element("call-microphone", in: app).label, "Allow the microphone for Nodus in Settings.")
        XCTAssertTrue(element("call-settings", in: app).exists)
        XCTAssertFalse(element("call-mute", in: app).isEnabled)
        element("call-leave", in: app).tap()
        XCTAssertTrue(element("call-join-bar", in: app).waitForExistence(timeout: 10))
    }

    @MainActor func testTheCallBarInLight() throws { try shots(.light) }
    @MainActor func testTheCallBarInDark() throws { try shots(.dark) }

    /// Screenshots: the bar on the board's project before joining, and in
    /// the call, unmuted, on an iPad in both orientations.
    @MainActor
    private func shots(_ look: Look) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare(state: "box")
        let app = try open(on: spare, look: look)
        XCTAssertTrue(element("call-join-bar", in: app).waitForExistence(timeout: 20), "no call bar on API")
        Screenshots.turning("call-1-join", look: look, in: self) { _ in self.tuck(app) }
        element("call-join", in: app).tap()
        XCTAssertTrue(element("call-person-me", in: app).waitForExistence(timeout: 20), "the phone never got in")
        element("call-mute", in: app).tap()
        XCTAssertTrue(waitUntil { self.label("call-mute", in: app) == "Mute" }, "never unmuted")
        Screenshots.turning("call-2-in", look: look, in: self) { _ in self.tuck(app) }
        element("call-leave", in: app).tap()
    }

    /// Launches on `machine` alone, with the phone's audio stood in for,
    /// and opens the API project, whose board has the call.
    @MainActor
    private func open(on machine: String, look: Look, microphone: Bool = true) throws -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = [
            "-NodusForgetMachines", "-NodusDevMachine", machine, "-NodusAppearance", look.rawValue,
            "-NodusCannedCall",
        ]
        if !microphone {
            app.launchArguments.append("denied")
        }
        app.launch()
        Columns.showSidebar(app)
        let row = element("project-p-api", in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 30), "no API")
        row.tap()
        XCTAssertTrue(app.navigationBars["API"].waitForExistence(timeout: 10), "API didn't open")
        tuck(app)
        return app
    }

    /// An iPad in portrait can leave the sidebar over the project, and the
    /// next tap outside it only puts it away: a tap on the detail beside
    /// does that first. In landscape the sidebar is a column of its own.
    @MainActor
    private func tuck(_ app: XCUIApplication) {
        guard Columns.iPad else { return }
        let window = app.windows.firstMatch.frame
        let sidebar = element("sidebar-needs", in: app)
        let tabs = app.segmentedControls["project-tabs"]
        if window.height > window.width ? sidebar.exists && sidebar.isHittable : !tabs.isHittable {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
            _ = waitUntil(timeout: 3) { !(sidebar.exists && sidebar.isHittable) || window.width > window.height }
        }
        XCTAssertTrue(waitUntil(timeout: 5) { tabs.isHittable }, "the project is covered")
    }

    /// The call controls the machine had, as `name args`.
    private func controls(of machine: String) throws -> [String] {
        try FakeMachine.calls(of: machine).compactMap { call in
            guard let name = call["call"] as? String, name.hasPrefix("call:") else { return nil }
            let args = try JSONSerialization.data(withJSONObject: call["args"] ?? [:], options: .sortedKeys)
            return "\(name) \(String(decoding: args, as: UTF8.self))"
        }
    }

    @MainActor
    private func label(_ id: String, in app: XCUIApplication) -> String? {
        let found = element(id, in: app)
        return found.exists ? found.label : nil
    }

    @MainActor
    private func element(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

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
