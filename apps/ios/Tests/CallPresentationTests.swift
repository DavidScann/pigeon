import XCTest

final class CallPresentationTests: XCTestCase {
    func testMinimizeNavigateReturnAndEnd() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-demo-call"]
        app.launch()
        let minimize = app.buttons.matching(NSPredicate(format: "identifier == 'call-minimize' OR label == 'Minimize call'")).firstMatch
        XCTAssertTrue(minimize.waitForExistence(timeout: 15))
        minimize.tap()
        let banner = app.buttons["call-return-banner"]
        XCTAssertTrue(banner.waitForExistence(timeout: 6))
        app.tabBars.buttons["Menu"].tap()
        XCTAssertTrue(app.buttons["Settings"].waitForExistence(timeout: 6))
        banner.tap()
        XCTAssertTrue(minimize.waitForExistence(timeout: 6))
        app.buttons["End call"].tap()
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 6))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.buttons["Settings"].waitForExistence(timeout: 6))
        XCTAssertFalse(banner.exists)
        XCTAssertFalse(minimize.exists)
    }
}
