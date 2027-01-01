import XCTest

/// A future simulator pass can run these with a made-up account and no live Stories requests.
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
        app.tabBars.buttons["Menu"].tap()
        app.buttons["Settings"].tap()
        let toggle = app.switches["story.enabled"]
        for _ in 0..<5 where !toggle.isHittable { app.swipeUp() }
        XCTAssertTrue(toggle.waitForExistence(timeout: 5))
        XCTAssertEqual(toggle.value as? String, "0")
        toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        let receipts = app.switches["story.receipts"]
        if !receipts.isHittable { app.swipeUp() }
        XCTAssertTrue(receipts.waitForExistence(timeout: 5))
        XCTAssertEqual(receipts.value as? String, "1")
        receipts.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        XCTAssertEqual(receipts.value as? String, "0")
        app.tabBars.buttons["Chats"].tap()
        XCTAssertTrue(app.buttons["Your notes and story"].waitForExistence(timeout: 5))
        app.buttons["Your notes and story"].tap()
        XCTAssertTrue(app.buttons["New note"].firstMatch.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Add photo to story"].firstMatch.exists)
    }
}
