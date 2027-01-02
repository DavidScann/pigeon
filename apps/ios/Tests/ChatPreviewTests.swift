import XCTest

/// Simulator regressions use the existing, entirely generated -demo inbox.
final class ChatPreviewTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["chat-link-101"].waitForExistence(timeout: 15))
    }

    private func menu(_ thread: String) {
        let row = app.buttons["chat-link-" + thread]
        XCTAssertTrue(row.waitForExistence(timeout: 6))
        // The row enters the accessibility tree before the inbox transition finishes.
        XCTAssertTrue(row.wait(for: \.isHittable, toEqual: true, timeout: 6))
        row.press(forDuration: 1.2)
        guard app.buttons["Open chat"].waitForExistence(timeout: 8) else {
            let folder = URL(fileURLWithPath: "/tmp/pigeon-pictures")
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try? XCUIScreen.main.screenshot().pngRepresentation.write(to: folder.appendingPathComponent("tap-missing-preview-\(thread).png"))
            XCTFail("Long press did not open the chat menu. \(app.debugDescription.prefix(2000))")
            return
        }
        XCTAssertTrue(app.buttons["Preview messages"].exists)
        XCTAssertFalse(app.textViews.firstMatch.exists, "A preview must not mount a conversation or composer")
    }

    private func showPreview() {
        app.buttons["Preview messages"].tap()
        XCTAssertTrue(app.buttons["chat-preview-done"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["chat-preview-title"].waitForExistence(timeout: 6))
        XCTAssertFalse(app.textViews.firstMatch.exists)
    }

    private func dismissPreview() {
        let done = app.buttons["chat-preview-done"]
        XCTAssertTrue(done.isHittable)
        done.tap()
        XCTAssertTrue(done.waitForNonExistence(timeout: 12))
        XCTAssertTrue(app.staticTexts["chat-preview-title"].waitForNonExistence(timeout: 12))
    }

    func testPreviewUsesSavedMessagesAndKeepsUnreadAfterDismissal() {
        let row = app.buttons["chat-link-101"]
        XCTAssertTrue(row.label.contains("Unread"))
        let before = row.label
        menu("101")
        XCTAssertTrue(app.buttons["Mark as read"].exists)
        XCTAssertTrue(app.buttons["Chat info"].exists)
        showPreview()
        let latest = app.staticTexts["chat-preview-message-m9"]
        XCTAssertTrue(latest.waitForExistence(timeout: 6))
        XCTAssertEqual(latest.label, "Perfect. See you at 10 ☕")
        XCTAssertEqual(app.staticTexts["chat-preview-message-m7"].label, "Voice message")
        dismissPreview()
        XCTAssertEqual(row.label, before, "Previewing and dismissing must not mark the chat read")
        XCTAssertFalse(app.textViews.firstMatch.exists)
    }

    func testGroupAuthorsAndExistingContextActions() {
        menu("102")
        showPreview()
        let author = app.staticTexts["chat-preview-author-g5"]
        XCTAssertTrue(author.waitForExistence(timeout: 6))
        XCTAssertEqual(author.label, "Alex Rivera")
        XCTAssertEqual(app.staticTexts["chat-preview-author-g6"].label, "You")
        dismissPreview()
        menu("102")
        XCTAssertTrue(app.buttons["Pin"].exists || app.buttons["Unpin"].exists)
        XCTAssertTrue(app.buttons["Mute"].exists || app.buttons["Unmute"].exists)
        XCTAssertTrue(app.buttons["Archive"].exists)
        XCTAssertTrue(app.buttons["Delete"].exists)
        app.buttons["Open chat"].tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 6), "The explicit menu action still opens the conversation")
    }

    func testRequestsAndArchiveAlsoHavePreviews() {
        app.buttons["inbox.menu"].tap()
        app.staticTexts["Message requests"].tap()
        menu("107")
        XCTAssertFalse(app.buttons["Mark as read"].exists)
        showPreview()
        XCTAssertTrue(app.staticTexts["chat-preview-message-r1"].waitForExistence(timeout: 6))
        dismissPreview()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.staticTexts["Archive"].tap()
        menu("108")
        XCTAssertTrue(app.buttons["Unarchive"].exists)
        showPreview()
        XCTAssertTrue(app.staticTexts["chat-preview-message-p1"].waitForExistence(timeout: 6))
    }

    func testSwipeActionsStillWorkAfterDismissingPreview() {
        menu("101")
        showPreview()
        dismissPreview()
        app.buttons["chat-link-101"].swipeLeft()
        XCTAssertTrue(app.buttons["Delete"].waitForExistence(timeout: 6))
        XCTAssertTrue(app.buttons["Archive"].exists)
    }
}
