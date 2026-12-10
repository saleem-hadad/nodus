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
        let app = try launch(nil)
        let shop = project("p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30))
        shop.tap()
        XCTAssertTrue(app.navigationBars["Shop"].waitForExistence(timeout: 10))
    }

    @MainActor
    private func showsTheProjects(_ look: Look) throws {
        let app = try launch(look)

        let shop = project("p-shop", in: app)
        XCTAssertTrue(shop.waitForExistence(timeout: 30), "the fake machine's projects never showed")
        XCTAssertEqual(shop.label, "Shop, 1 working · 2 waiting")
        XCTAssertEqual(project("p-site", in: app).label, "Website, 1 working · 0 waiting")
        XCTAssertFalse(project("p-old", in: app).exists, "an archived project is listed")
        XCTAssertTrue(app.staticTexts["Studio"].exists)
        XCTAssertTrue(app.staticTexts["Mac"].exists)
        // The most recently opened first, as on the Mac.
        XCTAssertLessThan(shop.frame.minY, project("p-site", in: app).frame.minY)

        let calls = FakeMachine.calls()
        XCTAssertTrue(calls.contains("projects:list"), calls)
        XCTAssertTrue(calls.contains("projects:stats"), calls)

        look.waitForIt()
        Screenshots.take("projects", look: look, in: self)
    }

    /// Starts the app pointed at the fake machine, in `look` when there's
    /// one.
    @MainActor
    private func launch(_ look: Look?) throws -> XCUIApplication {
        continueAfterFailure = false
        let machine = try FakeMachine.url()
        let app = XCUIApplication()
        app.launchArguments = ["-NodusForgetMachines", "-NodusDevMachine", machine, "-NodusDevToken", "dev"]
        if let look {
            app.launchArguments += ["-NodusAppearance", look.rawValue]
        }
        app.launch()
        Columns.showSidebar(app)
        return app
    }

    @MainActor
    private func project(_ id: String, in app: XCUIApplication) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: "project-\(id)").firstMatch
    }
}
