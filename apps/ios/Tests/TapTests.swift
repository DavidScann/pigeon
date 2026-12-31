import XCTest

/// Taps through the app with its made-up inbox. Nothing is connected, so nothing is ever sent.
final class TapTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        guard !name.contains("Login") else { return }
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Weekend plans"].waitForExistence(timeout: 15))
    }

    /// The simulator shares the Mac's /tmp, which the build collects its pictures from.
    private func picture(_ name: String) {
        let folder = URL(fileURLWithPath: "/tmp/pigeon-pictures")
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: folder.appendingPathComponent("tap-\(name).png"))
    }

    private func shows(_ what: XCUIElement, _ about: String, seconds: Double = 6, line: UInt = #line) {
        if !what.waitForExistence(timeout: seconds) { picture("missing-" + about.replacingOccurrences(of: " ", with: "-")); XCTFail("Not shown: " + about, line: line) }
    }

    private func text(_ part: String) -> XCUIElement { app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", part)).firstMatch }

    private func open(_ chat: String) {
        app.staticTexts[chat].firstMatch.tap()
        shows(app.textViews.firstMatch, "the box of " + chat)
    }

    func testUnreadChatsCanBeMarkedReadWithoutOpening() {
        let maya = app.buttons["chat-link-101"], jordan = app.buttons["chat-link-104"]
        let group = app.buttons["chat-link-102"]
        XCTAssertTrue(group.exists)
        app.buttons["Unread"].tap()
        expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: group)
        waitForExpectations(timeout: 8)
        shows(jordan, "unread chats")
        XCTAssertTrue(maya.exists)
        XCTAssertFalse(group.exists)
        maya.press(forDuration: 0.8)
        shows(app.buttons["Mark as read"], "mark unread chat as read")
        app.buttons["Mark as read"].tap()
        expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: maya)
        waitForExpectations(timeout: 8)
        XCTAssertTrue(jordan.exists)
        XCTAssertFalse(app.textViews.firstMatch.exists)
        app.buttons["All"].tap()
        shows(group, "all chats after leaving unread")
        XCTAssertFalse(maya.label.contains("Unread"))
    }

    func testFavoriteStickerCanBeAddedAndRemoved() {
        open("Weekend plans")
        app.buttons["Stickers and GIFs"].tap()
        let recent = app.buttons["Sticker"].firstMatch, favorite = app.buttons["Favorite sticker"].firstMatch
        shows(recent, "recent sticker")
        recent.press(forDuration: 0.8)
        shows(app.buttons["Add to Favorites"], "add sticker to favorites")
        app.buttons["Add to Favorites"].tap()
        app.buttons["Favorites"].tap()
        shows(favorite, "saved favorite sticker")
        favorite.press(forDuration: 0.8)
        shows(app.buttons["Remove from Favorites"], "remove sticker from favorites")
        app.buttons["Remove from Favorites"].tap()
        shows(text("Hold a recent sticker"), "empty favorites")
        app.buttons["Recent"].tap()
        shows(recent, "recent sticker after removing favorite")
    }

    func testTapOlderOutgoingMessageForDelivery() {
        open("Weekend plans")
        let earlier = text("Count me in")
        for _ in 0..<2 where !earlier.isHittable { app.swipeDown() }
        shows(earlier, "earlier group message")
        earlier.tap()
        shows(text("Seen by"), "read receipt for the earlier message")
        picture("delivery")
    }

    func testTurningOffSendingKeepsTheDraft() {
        app.tabBars.buttons["Menu"].tap()
        app.buttons["Settings"].tap()
        let toggle = app.switches["sending.allowed"]
        for _ in 0..<3 where !toggle.isHittable { app.swipeUp() }
        shows(toggle, "Allow sending")
        XCTAssertEqual(toggle.value as? String, "1")
        toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        XCTAssertEqual(toggle.value as? String, "0")
        app.tabBars.buttons["Chats"].tap()
        open("Weekend plans")
        shows(app.buttons["Sending is off. Open Settings"], "the paused sending notice")
        let box = app.textViews.firstMatch
        box.tap()
        box.typeText("Save this draft")
        app.buttons["Send"].tap()
        XCTAssertEqual(box.value as? String, "Save this draft")
        picture("sending-off")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        shows(text("Save this draft"), "the preserved draft")
    }

    func testSeveralMessagesWaitWhileTheBoxStaysFree() {
        open("Weekend plans")
        let box = app.textViews.firstMatch
        box.tap()
        for words in ["First one", "Second one", "Third one"] {
            box.typeText(words)
            app.buttons["Send"].tap()
            shows(text(words), words)
        }
        picture("queued")
        XCTAssertTrue(text("First one").exists && text("Second one").exists)
        // A draft stays with its chat.
        box.typeText("Half a thought")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        shows(text("Half a thought"), "the draft in the list")
        picture("draft")
    }

    func testSwipeRepliesAndHoldOpensTheMenu() {
        open("Weekend plans")
        let message = text("bring the snacks")
        shows(message, "the message")
        // Slanted on purpose.
        let from = message.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5))
        from.press(forDuration: 0.02, thenDragTo: from.withOffset(CGVector(dx: 130, dy: 45)))
        shows(text("Replying to"), "the reply after a swipe")
        picture("reply")
        app.buttons["Cancel"].firstMatch.tap()
        text("bring the snacks").press(forDuration: 0.8)
        shows(app.buttons["Forward"], "the menu after a hold")
        picture("menu")
        app.buttons["Forward"].tap()
        shows(app.navigationBars["Forward"], "forwarding")
        app.buttons["Done"].tap()
    }

    func testPhotosOpenAndClose() {
        open("Maya Chen")
        shows(app.staticTexts["0:09"], "the voice message duration")
        picture("photos-chat")
        let photo = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Photo from'")).firstMatch
        shows(photo, "a photo")
        photo.tap()
        shows(app.buttons["Forward"], "the viewer")
        picture("viewer")
        app.swipeLeft()
        XCTAssertTrue(app.buttons["Forward"].exists)
        app.buttons["Close"].tap()
        shows(app.textViews.firstMatch, "the chat again")
    }

    func testSearchFindsAndOpensAMessage() {
        app.swipeDown()
        let field = app.searchFields.firstMatch
        shows(field, "the search field")
        field.tap()
        field.typeText("croissants")
        shows(text("croissants again"), "the found message")
        picture("search")
        text("croissants again").tap()
        shows(app.textViews.firstMatch, "the chat")
        shows(text("croissants again"), "the message in its chat")
        picture("search-jump")
    }

    func testChatInfoAndItsSheets() {
        open("Weekend plans")
        app.navigationBars.staticTexts["Weekend plans"].firstMatch.tap()
        shows(app.buttons["Quick reaction"].exists ? app.buttons["Quick reaction"] : text("Quick reaction"), "chat info")
        text("Quick reaction").tap()
        shows(app.buttons["This device only"], "quick reactions")
        picture("quick-reaction")
        app.buttons["This device only"].tap()
        let members = text("Members")
        shows(members, "members")
        members.tap()
        shows(text("Admin"), "an admin")
        picture("members")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.swipeUp()
        shows(text("View media, files & links"), "shared media")
        text("View media, files & links").tap()
        shows(app.buttons["Links"], "the lists of shared media")
        app.buttons["Links"].tap()
        picture("links")
    }

    func testMenuSettingsAndNewMessage() {
        app.buttons["New message"].tap()
        shows(app.navigationBars["New message"], "new message")
        shows(text("Suggested"), "suggested people")
        XCTAssertFalse(text("Type a name").exists)
        picture("new-message")
        app.buttons["New group"].tap()
        shows(app.navigationBars["New group"], "new group")
        app.staticTexts["Noah Kim"].firstMatch.tap()
        picture("new-group")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.buttons["Cancel"].firstMatch.tap()
        app.tabBars.buttons["Menu"].tap()
        text("Message requests").tap()
        shows(text("Sam Okafor"), "a request")
        text("Sam Okafor").tap()
        shows(app.buttons["Accept"], "the request's buttons")
        picture("request")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        text("Settings").tap()
        shows(text("Dark mode"), "settings")
        app.swipeUp()
        picture("settings-below")
        app.swipeUp()
        shows(text("App version"), "the version")
    }

    func testLoginPageOpensAndTheEngineReachesFacebook() {
        app.launchArguments = ["-stranger"]
        app.launch()
        let answer = text("Answer:")
        shows(answer, "an answer from Facebook", seconds: 45)
        picture("stranger")
        // "http" would mean that no page came at all.
        XCTAssertTrue(["logged_out", "unexpected_page", "bootstrap_parse", "checkpoint"].contains { answer.label.hasSuffix($0) }, answer.label)
        app.buttons["Log in with Facebook"].tap()
        shows(app.webViews.firstMatch, "the login page")
        shows(app.webViews.textFields.firstMatch, "a field on Facebook's page", seconds: 25)
        sleep(4)
        picture("login")
        app.buttons["Cancel"].firstMatch.tap()
        shows(app.buttons["Log in with Facebook"], "the first screen again")
    }
}
