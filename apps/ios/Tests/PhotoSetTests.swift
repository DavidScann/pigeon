import XCTest

/// Simulator regressions over the existing made-up inbox; no login or phone is involved.
final class PhotoSetTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Maya Chen"].firstMatch.waitForExistence(timeout: 15))
        app.staticTexts["Maya Chen"].firstMatch.tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 8))
    }

    private func current(_ id: String) -> XCUIElement { app.staticTexts["viewer-current-" + id] }

    func testATapOpensTheChosenPhotoOfTheSet() {
        let first = app.descendants(matching: .any)["photo-set-tile-m5"]
        let second = app.descendants(matching: .any)["photo-set-tile-m6"]
        XCTAssertTrue(first.waitForExistence(timeout: 8))
        XCTAssertTrue(second.exists)
        XCTAssertTrue(first.label.hasPrefix("Photo 1 of 2"))
        XCTAssertTrue(second.label.hasPrefix("Photo 2 of 2"))
        second.tap()
        XCTAssertTrue(current("m6").waitForExistence(timeout: 6))
        app.swipeRight()
        XCTAssertTrue(current("m5").waitForExistence(timeout: 6))
        app.buttons["Close"].tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 6))
        first.tap()
        XCTAssertTrue(current("m5").waitForExistence(timeout: 6))
        app.swipeLeft()
        XCTAssertTrue(current("m6").waitForExistence(timeout: 6))
    }

    func testSharedMediaStartsOnTheChosenPhotoWithOlderOnTheLeft() {
        app.navigationBars.staticTexts["Maya Chen"].firstMatch.tap()
        let shared = app.staticTexts["View media, files & links"].firstMatch
        for _ in 0..<3 where !shared.isHittable { app.swipeUp() }
        XCTAssertTrue(shared.waitForExistence(timeout: 6))
        shared.tap()
        let newest = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Photo,'")).firstMatch
        XCTAssertTrue(newest.waitForExistence(timeout: 6))
        newest.tap()
        XCTAssertTrue(current("m6").waitForExistence(timeout: 6))
        app.swipeRight()
        XCTAssertTrue(current("m5").waitForExistence(timeout: 6))
        app.swipeRight()
        XCTAssertTrue(current("m4").waitForExistence(timeout: 6))
    }
}
