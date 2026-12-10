import XCTest

/// A paired Mac that stops answering (27 MOB-102, MOB-111, MOB-112): a spare
/// fake machine, paired, then stopped as a Mac goes to sleep. Its group says
/// `Asleep · last seen …`, its projects stay as they were, dimmed, and open
/// read-only from the snapshot on disk, after a relaunch too.
final class AwayUITests: XCTestCase {
    @MainActor
    func testAnAsleepMacOpensReadOnlyInLight() throws {
        try anAsleepMacOpensReadOnly(.light)
    }

    @MainActor
    func testAnAsleepMacOpensReadOnlyInDark() throws {
        try anAsleepMacOpensReadOnly(.dark)
    }

    @MainActor
    private func anAsleepMacOpensReadOnly(_ look: Look) throws {
        continueAfterFailure = false
        let spare = try FakeMachine.spare()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusAppearance", look.rawValue]
        app.launch()

        XCUIDevice.shared.system.open(try XCTUnwrap(URL(string: try FakeMachine.pairLink(spare))))
        Springboard.allowOpen()
        let studio = app.descendants(matching: .any).matching(identifier: "pair-Studio").firstMatch
        XCTAssertTrue(waitFor(studio, label: "Studio, Mac, Paired"), "never paired: \(studio.label)")
        app.buttons["Done"].tap()
        Columns.showSidebar(app)
        let shop = project("p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30))
        XCTAssertFalse(app.staticTexts["machine-state"].exists, "a connected machine has a state: \(state(app))")

        try FakeMachine.stop(spare)
        let asleep = app.staticTexts["machine-state"]
        XCTAssertTrue(asleep.waitForExistence(timeout: 30), "it never went away")
        XCTAssertTrue(waitFor(asleep, labelStartingWith: "Asleep · last seen "), "not asleep: \(asleep.label)")
        // As they last were (MOB-111), and nothing reachable: Tailscale, at
        // the end of the list, on an iPhone under what needs you.
        XCTAssertEqual(shop.label, "Shop, 1 working · 2 waiting")
        let tailscale = app.staticTexts["Turn on Tailscale on this phone"]
        reveal(tailscale, in: app)
        XCTAssertTrue(tailscale.waitForExistence(timeout: 10))
        look.waitForIt()
        Screenshots.take("away", look: look, in: self)
        reveal(shop, in: app)

        shop.tap()
        let bar = app.staticTexts["read-only"]
        XCTAssertTrue(bar.waitForExistence(timeout: 10), "no read-only bar")
        XCTAssertTrue(bar.label.hasPrefix("Read-only · last seen "), bar.label)
        XCTAssertTrue(app.navigationBars["Shop"].exists)
        Screenshots.take("away-read-only", look: look, in: self)

        // The snapshot is on disk: a relaunch shows it before, and without,
        // the machine.
        app.terminate()
        app.launchArguments = ["-NodusAppearance", look.rawValue]
        app.launch()
        Columns.showSidebar(app)
        XCTAssertTrue(project("p-shop", in: app).waitForExistence(timeout: 10), "no snapshot after a relaunch")
        let again = app.staticTexts["machine-state"]
        XCTAssertTrue(again.waitForExistence(timeout: 30))
        XCTAssertTrue(waitFor(again, labelStartingWith: "Asleep · last seen "), "not asleep: \(again.label)")
        look.waitForIt()
        Screenshots.take("away-relaunched", look: look, in: self)
    }

    @MainActor
    private func project(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "project-\(id)").firstMatch
    }

    @MainActor
    private func state(_ app: XCUIApplication) -> String {
        app.staticTexts["machine-state"].label
    }
}
