import XCTest

/// Drive the ordinary inbox and read paths with simulator-only bridge answers.
/// These tests have no remote session, never submit a PIN, and never post or send.
final class InboxDiscoveryTests: XCTestCase {
    private var app: XCUIApplication!

    private func launch(_ extra: String...) {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-demo", "-demo-discovery"] + extra
        app.launch()
    }

    private func capture(_ name: String) {
        let folder = URL(fileURLWithPath: "/tmp/pigeon-pictures")
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: folder.appendingPathComponent("tap-\(name).png"))
    }

    private func require(_ item: XCUIElement, _ name: String, line: UInt = #line) {
        if !item.waitForExistence(timeout: 12) {
            capture("missing-" + name)
            XCTFail("Expected \(name) to appear", line: line)
        }
    }

    func testInboxRowsStayCompactWithSeparateUpdateTargets() {
        launch("-demo-tray")
        let first = app.buttons["chat-link-101"]
        let second = app.buttons["chat-link-102"]
        let note = app.buttons["Share a note"]
        let photo = app.buttons["Add photo to story"]
        require(first, "first-chat")
        require(second, "second-chat")
        require(note, "note-target")
        require(photo, "story-target")
        for target in [note, photo, first, second] {
            XCTAssertGreaterThanOrEqual(target.frame.height, 44, target.identifier)
            XCTAssertGreaterThanOrEqual(target.frame.width, 44, target.identifier)
        }
        XCTAssertLessThanOrEqual(note.frame.maxY, photo.frame.minY)
        XCTAssertLessThanOrEqual(photo.frame.maxY, first.frame.minY)
        // Measure row pitch so extra padding outside a button is also counted.
        let pitch = second.frame.midY - first.frame.midY
        XCTAssertGreaterThanOrEqual(pitch, 50)
        XCTAssertLessThanOrEqual(pitch, 76)
    }

    func testScrollBeyondInitialSavedPageAndReturnToLatest() {
        launch("-demo-long-history")
        let row = app.buttons["chat-link-106"]
        require(row, "long-chat")
        row.tap()
        let latest = app.staticTexts["Anytime! Let's do it again soon."]
        require(latest, "latest-before-scroll")
        let older = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Older entry "))
        // SwiftUI can prefetch a row outside the viewport. Require a visible message.
        let viewport = app.frame.insetBy(dx: 0, dy: 150)
        func reachedOlderPage() -> Bool {
            older.allElementsBoundByIndex.contains { viewport.contains($0.frame) && !$0.frame.isEmpty }
        }
        for _ in 0..<10 where !reachedOlderPage() { app.swipeDown() }
        capture("older-page")
        XCTAssertTrue(reachedOlderPage())
        let jump = app.buttons["Jump to latest message"]
        require(jump, "jump-from-older-page")
        jump.tap()
        require(latest, "latest-after-scroll")
        XCTAssertTrue(latest.isHittable)
        XCTAssertTrue(app.textViews.firstMatch.isHittable)
    }

    func testAccessibilityTextLeavesRoomForChatNamesAndComposer() {
        launch("-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityL")
        let first = app.buttons["chat-link-101"]
        let second = app.buttons["chat-link-102"]
        require(first, "large-first-chat")
        require(second, "large-second-chat")
        XCTAssertGreaterThan(first.frame.height, 76)
        XCTAssertLessThanOrEqual(first.frame.maxY, second.frame.minY)
        XCTAssertTrue(first.label.contains("Maya Chen"))
        XCTAssertTrue(first.label.contains("Unread"))
        first.tap()
        let field = app.textViews.firstMatch
        let stickers = app.buttons["Stickers and GIFs"]
        require(field, "large-composer")
        require(stickers, "large-stickers")
        XCTAssertGreaterThanOrEqual(field.frame.width, 100)
        XCTAssertGreaterThanOrEqual(stickers.frame.width, 44)
        XCTAssertLessThanOrEqual(field.frame.maxX, stickers.frame.minX + 0.5)
        capture("composer-large")
    }

    func testEligibleAccountOffersRecoveryOnceAndCanReturnFromMenu() {
        launch("-demo-pin")
        let field = app.secureTextFields.firstMatch
        require(field, "eligible-pin")
        capture("login-restore")
        XCTAssertFalse(app.buttons["restore.submit"].isEnabled)
        app.buttons["restore.close"].tap()
        require(app.buttons["chat-link-101"], "inbox-after-skip")
        let reappeared = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == true"), object: field)
        reappeared.isInverted = true
        wait(for: [reappeared], timeout: 1.5)
        app.buttons["inbox.menu"].tap()
        app.staticTexts["Restore chat history"].firstMatch.tap()
        require(field, "manual-pin")
    }

    func testEnableFromInboxAndOpenReceivedNoteAndStory() {
        launch()
        let enable = app.buttons["story.enable.inbox"]
        require(enable, "enable-updates")
        XCTAssertFalse(app.secureTextFields.firstMatch.exists)
        let recent = app.buttons["active.chat.105"]
        require(recent, "recent-contact")
        XCTAssertTrue(recent.label.contains("minutes ago"))
        enable.tap()
        let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Coffee at ten")).firstMatch
        require(note, "received-note")
        let story = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Alex Rivera, unread story")).firstMatch
        require(story, "received-story")
        XCTAssertFalse(app.buttons["active.chat.101"].exists, "Maya already has a tile for her note")
        XCTAssertFalse(recent.exists, "Sofia’s active badge belongs on her note tile")
        capture("notes-and-stories")
        note.tap()
        require(app.staticTexts["note.content"], "note-content")
        capture("received-note")
        app.buttons["Close"].firstMatch.tap()
        require(story, "story-after-note")
        story.tap()
        require(app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Story photo")).firstMatch, "story-photo")
        capture("received-story")
        app.buttons["Close stories"].firstMatch.tap()
        require(app.buttons["Share a note"], "write-note")
        app.buttons["Share a note"].firstMatch.tap()
        require(app.navigationBars["Your note"], "note-composer")
        XCTAssertFalse(app.buttons["note.share"].isEnabled)
        capture("new-note")
    }

    func testResolveUnlistedChatThemeAndApplyListedThemeLocally() {
        launch()
        let maya = app.buttons["chat-link-101"]
        require(maya, "theme-inbox")
        maya.tap()
        let title = app.navigationBars.staticTexts["Maya Chen"].firstMatch
        require(title, "themed-chat-title")
        require(app.textViews.firstMatch, "themed-chat")
        capture("sea-glass")
        title.tap()
        require(app.staticTexts["Sea glass"].firstMatch, "custom-theme-name")
        app.staticTexts["Theme"].firstMatch.tap()
        let choice = app.buttons["Blue hour"]
        for _ in 0..<3 where !choice.isHittable { app.swipeUp() }
        require(choice, "listed-theme")
        capture("theme-list")
        choice.tap()
        let apply = app.buttons["Use on this device"]
        require(apply, "theme-preview")
        capture("theme-preview")
        apply.tap()
        require(app.staticTexts["Quick reaction"].firstMatch, "chat-info-after-apply")
        require(app.staticTexts["Blue hour"].firstMatch, "saved-theme")
        app.navigationBars.buttons.firstMatch.tap()
        require(title, "recolored-chat")
        capture("blue-hour")
    }
}
