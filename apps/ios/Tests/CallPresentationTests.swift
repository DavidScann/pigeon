import XCTest

final class CallPresentationTests: XCTestCase {
    private func capture(_ name: String) {
        let folder = URL(fileURLWithPath: "/tmp/pigeon-pictures")
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: folder.appendingPathComponent("tap-call-" + name + ".png"))
    }

    func testMinimizeNavigateReturnAndEnd() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-demo-call"]
        app.launch()
        let minimize = app.buttons.matching(NSPredicate(format: "identifier == 'call-minimize' OR label == 'Minimize call'")).firstMatch
        XCTAssertTrue(minimize.waitForExistence(timeout: 15))
        capture("expanded")
        minimize.tap()
        let banner = app.buttons["call-return-banner"]
        let found = banner.waitForExistence(timeout: 8)
        capture("minimized")
        XCTAssertTrue(found, "Return button missing after minimizing. \(app.debugDescription.prefix(3000))")
        XCTAssertFalse(minimize.exists)
        XCTAssertTrue(banner.isHittable)
        app.tabBars.buttons["Menu"].tap()
        XCTAssertTrue(app.buttons["Settings"].waitForExistence(timeout: 6))
        capture("menu")
        banner.tap()
        XCTAssertTrue(minimize.waitForExistence(timeout: 6))
        let end = app.buttons["End call"]
        if !end.isHittable { app.swipeUp() }
        end.tap()
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 6))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.buttons["Settings"].waitForExistence(timeout: 6))
        XCTAssertFalse(banner.exists)
        XCTAssertFalse(minimize.exists)
    }
}
