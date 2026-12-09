import XCTest

final class NodusUITests: XCTestCase {
    @MainActor
    func testLaunches() {
        XCUIApplication().launch()
    }
}
