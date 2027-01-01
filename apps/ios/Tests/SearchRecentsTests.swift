import XCTest

/// Generated demo inbox only. These paths type search text and open chats without sending anything.
final class SearchRecentsTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["chat-link-101"].waitForExistence(timeout: 15))
    }

    @discardableResult private func search(_ words: String = "") -> XCUIElement {
        let field = app.searchFields.firstMatch
        if !field.isHittable { app.swipeDown() }
        XCTAssertTrue(field.waitForExistence(timeout: 8))
        field.tap()
        if field.buttons["Clear text"].exists {
            field.buttons["Clear text"].tap()
            field.tap()
        } else if let previous = field.value as? String, previous != "Search", !previous.isEmpty {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: previous.count))
        }
        if !words.isEmpty { field.typeText(words) }
        return field
    }

    private func openFiltered(_ words: String, chat: String) {
        search(words)
        let destination = app.buttons["chat-link-" + chat]
        XCTAssertTrue(destination.waitForExistence(timeout: 8))
        destination.tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 8), "A filtered chat opens the conversation directly")
    }

    private func backToSearch() {
        app.navigationBars.buttons.firstMatch.tap()
        search()
    }

    private func requireAbsent(_ element: XCUIElement, line: UInt = #line) {
        let absent = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: element)
        XCTAssertEqual(XCTWaiter.wait(for: [absent], timeout: 8), .completed, line: line)
    }

    func testFilteredChatsBecomeDirectRecentDestinationsAndCanBeRemovedIndividually() {
        openFiltered("Maya", chat: "101")
        backToSearch()
        openFiltered("Weekend", chat: "102")
        backToSearch()

        let maya = app.buttons["search-recent-open-101"]
        let weekend = app.buttons["search-recent-open-102"]
        XCTAssertTrue(maya.waitForExistence(timeout: 8))
        XCTAssertTrue(weekend.exists)
        XCTAssertEqual(maya.label, "Open Maya Chen")
        XCTAssertEqual(weekend.label, "Open Weekend plans")
        XCTAssertLessThan(weekend.frame.minY, maya.frame.minY, "Newest search destination is first")
        maya.tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 8))
        XCTAssertTrue(app.navigationBars.staticTexts["Maya Chen"].firstMatch.waitForExistence(timeout: 8))
        XCTAssertFalse(app.searchFields["Search in conversation"].exists, "A recent destination does not reopen a query")
        backToSearch()

        XCTAssertTrue(maya.waitForExistence(timeout: 8))
        app.buttons["search-recent-remove-102"].tap()
        requireAbsent(weekend)
        XCTAssertTrue(maya.exists, "Removing one destination leaves the others")
        XCTAssertTrue(app.buttons["Weekend"].exists, "Removing a destination preserves typed-query history")
        XCTAssertFalse(app.textViews.firstMatch.exists, "Remove does not open a conversation")
    }

    func testMessageSearchRecordsItsChatAndClearPreservesQueryHistory() {
        search("croissants")
        let result = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "croissants again")).firstMatch
        XCTAssertTrue(result.waitForExistence(timeout: 8))
        result.tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 8))
        backToSearch()
        let recent = app.buttons["search-recent-open-101"]
        XCTAssertTrue(recent.waitForExistence(timeout: 8), "Opening a message records its containing chat")
        let query = app.buttons["croissants"]
        XCTAssertTrue(query.exists)
        app.buttons["search-recents-clear"].tap()
        requireAbsent(recent)
        XCTAssertTrue(query.exists, "Clear recent chats preserves the earlier query history")
        query.tap()
        XCTAssertTrue(result.waitForExistence(timeout: 8), "A saved query can still run after clearing destinations")
    }

    func testOrdinaryInboxOpenDoesNotCreateARecentSearchDestination() {
        app.buttons["chat-link-101"].tap()
        XCTAssertTrue(app.textViews.firstMatch.waitForExistence(timeout: 8))
        backToSearch()
        XCTAssertFalse(app.buttons["search-recent-open-101"].exists)
        XCTAssertFalse(app.buttons["search-recents-clear"].exists)
    }
}
