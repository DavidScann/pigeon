import XCTest

final class ShareTests: XCTestCase {
    private func review(_ argument: String) -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo", argument]
        app.launch()
        XCTAssertTrue(app.navigationBars["Review share"].waitForExistence(timeout: 15))
        let folder = URL(fileURLWithPath: "/tmp/pigeon-pictures")
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: folder.appendingPathComponent("tap" + argument + ".png"))
        return app
    }

    func testReviewTextBeforeSelectingChats() {
        let app = review("-share-text")
        let editor = app.textViews["share-text"]
        XCTAssertTrue(editor.waitForExistence(timeout: 5))
        XCTAssertEqual(editor.value as? String, "A link to review https://example.org")
        XCTAssertFalse(app.navigationBars["Send to"].exists)
        app.buttons["share-choose"].tap()
        XCTAssertTrue(app.navigationBars["Send to"].waitForExistence(timeout: 6))
        XCTAssertTrue(app.staticTexts["Maya Chen"].firstMatch.waitForExistence(timeout: 6))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.navigationBars["Chats"].waitForExistence(timeout: 6))
    }

    func testRemoveFilesOrCancelWithoutSending() {
        let app = review("-share-files")
        XCTAssertTrue(app.buttons["share-choose"].isEnabled)
        app.buttons["Remove Document 1.txt"].tap()
        XCTAssertTrue(app.buttons["Remove Document 2.txt"].waitForExistence(timeout: 5))
        app.buttons["Remove Document 2.txt"].tap()
        let button = app.buttons["share-choose"]
        expectation(for: NSPredicate(format: "enabled == false"), evaluatedWith: button)
        waitForExpectations(timeout: 5)
        app.buttons["Cancel"].tap()
        XCTAssertTrue(app.navigationBars["Chats"].waitForExistence(timeout: 6))
    }
}
