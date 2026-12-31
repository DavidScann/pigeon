import XCTest

/// Optional simulator checks use only the app's generated demo inbox.
final class ReadVisibilityTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["chat-link-101"].waitForExistence(timeout: 15))
    }

    private func assertRead(_ row: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        let read = NSPredicate(format: "exists == true AND NOT (label CONTAINS 'Unread')")
        let settled = XCTNSPredicateExpectation(predicate: read, object: row)
        XCTAssertEqual(XCTWaiter.wait(for: [settled], timeout: 6), .completed, file: file, line: line)
    }

    func testInitialOpenReadsTheVisibleNewestMessage() {
        let row = app.buttons["chat-link-101"]
        XCTAssertTrue(row.label.contains("Unread"))
        row.tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 6))
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Perfect. See you")).firstMatch.waitForExistence(timeout: 6))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        assertRead(row)
    }

    func testExplicitMarkReadWorksWithoutOpeningTheConversation() {
        let row = app.buttons["chat-link-101"]
        XCTAssertTrue(row.label.contains("Unread"))
        row.press(forDuration: 0.8)
        XCTAssertTrue(app.buttons["Mark as read"].waitForExistence(timeout: 6))
        XCTAssertFalse(app.textViews.firstMatch.exists)
        app.buttons["Mark as read"].tap()
        assertRead(row)
        XCTAssertFalse(app.textViews.firstMatch.exists)
    }
}
