import XCTest

/// Only the simulator inbox is used. No live reads or posts.
final class StoryTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-demo", "-demo-discovery"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Weekend plans"].waitForExistence(timeout: 15))
    }

    func testStoriesRequireOptInAndShareTheReceiptSetting() {
        XCTAssertFalse(app.otherElements["story.tray"].exists)
        app.buttons["inbox.menu"].tap()
        app.buttons["Settings"].tap()
        let toggle = app.switches["story.enabled"]
        XCTAssertTrue(toggle.waitForExistence(timeout: 5))
        XCTAssertEqual(toggle.value as? String, "0")
        toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        XCTAssertFalse(app.switches["story.receipts"].exists)
        let receipts = app.switches["privacy.activity"]
        for _ in 0..<3 where !receipts.isHittable { app.swipeUp() }
        XCTAssertTrue(receipts.waitForExistence(timeout: 5))
        XCTAssertEqual(receipts.value as? String, "1")
        receipts.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        XCTAssertEqual(receipts.value as? String, "0")
        app.navigationBars.buttons.firstMatch.tap()
        app.navigationBars.buttons.firstMatch.tap()
        let add = app.buttons["Add photo to story"]
        XCTAssertTrue(add.waitForExistence(timeout: 8))
        XCTAssertTrue(app.buttons["Share a note"].exists)
        XCTAssertFalse(app.staticTexts["Notes and stories"].exists)
        XCTAssertFalse(app.buttons["New note"].exists)
        XCTAssertFalse(app.buttons["View story"].exists)
        add.tap()
        XCTAssertTrue(app.navigationBars["Add to story"].waitForExistence(timeout: 8))
        XCTAssertTrue(app.buttons["Choose photo"].exists)
        XCTAssertTrue(app.buttons["Share"].exists)
        XCTAssertFalse(app.buttons["Share"].isEnabled)
        app.buttons["Cancel"].tap()
        XCTAssertTrue(add.waitForExistence(timeout: 6))
    }
}
