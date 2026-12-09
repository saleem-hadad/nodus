import XCTest

/// The projects by machine (27 MOB-110), from the fake machine a debug
/// build is given at launch (MOB-196), in light and dark.
final class ProjectsUITests: XCTestCase {
    @MainActor
    func testTheFakeMachinesProjectsInLight() throws {
        try showsTheProjects(.light)
    }

    @MainActor
    func testTheFakeMachinesProjectsInDark() throws {
        try showsTheProjects(.dark)
    }

    /// Tapping a project opens it, with its name as the title (MOB-115).
    @MainActor
    func testAProjectOpens() throws {
        let app = try launch(.unspecified)
        let shop = project("p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30))
        shop.tap()
        XCTAssertTrue(app.navigationBars["Shop"].waitForExistence(timeout: 10))
    }

    @MainActor
    private func showsTheProjects(_ appearance: XCUIDevice.Appearance) throws {
        let app = try launch(appearance)

        let shop = project("p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30), "the fake machine's projects never showed")
        XCTAssertEqual(shop.label, "Shop, 1 working · 2 waiting")
        XCTAssertEqual(project("p-site", in: app).label, "Website, 1 working · 1 waiting")
        XCTAssertFalse(project("p-old", in: app).exists, "an archived project is listed")
        XCTAssertTrue(app.staticTexts["Studio"].exists)
        XCTAssertTrue(app.staticTexts["Mac"].exists)
        // The most recently opened first, as on the Mac.
        XCTAssertLessThan(shop.frame.minY, project("p-site", in: app).frame.minY)

        let calls = FakeMachine.calls()
        XCTAssertTrue(calls.contains("projects:list"), calls)
        XCTAssertTrue(calls.contains("projects:stats"), calls)

        Appearance.set(appearance)
        Screenshots.take("projects", appearance: appearance, in: self)
    }

    /// Starts the app in `appearance`, pointed at the fake machine, and puts
    /// the device's appearance back after the test. `Appearance.set` then
    /// waits for the app to show it.
    @MainActor
    private func launch(_ appearance: XCUIDevice.Appearance) throws -> XCUIApplication {
        continueAfterFailure = false
        let machine = try FakeMachine.url()
        let before = XCUIDevice.shared.appearance
        addTeardownBlock { @MainActor in
            XCUIDevice.shared.appearance = before
        }
        if appearance != .unspecified {
            XCUIDevice.shared.appearance = appearance
        }
        let app = XCUIApplication()
        app.launchArguments = ["-NodusDevMachine", machine, "-NodusDevToken", "dev"]
        app.launch()
        return app
    }

    @MainActor
    private func project(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "project-\(id)").firstMatch
    }
}
