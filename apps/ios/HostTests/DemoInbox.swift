import Foundation

enum DrawnFace { static func alone(_ value: String) -> Bool { false } }

@main enum DemoInbox {
    static func main() async throws {
        let directory = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let inbox = directory.appendingPathComponent("inbox.sqlite").path
        let account = "100000000000001"
        func ask(_ op: String, _ fields: Row = [:]) async throws -> Row {
            try await Engine.ask(fields.merging(["op": op, "account": account, "inbox": inbox]) { _, new in new })
        }
        func chat(_ thread: String, _ operation: String, _ fields: Row = [:]) async throws -> Row {
            try await ask("chat", ["thread": thread, "session": 0, "ask": [operation: fields]])
        }
        _ = try await ask("demo", ["long_history": true])
        var savedIDs: [String] = []
        var cursor: String?
        repeat {
            var request: Row = ["thread": "106", "limit": cursor == nil ? 60 : 80]
            if let cursor { request["cursor"] = cursor }
            let page = try await ask("messages", request)
            savedIDs += page.rows("rows").map { $0.text("id") }
            cursor = page.words("cursor")
            precondition(savedIDs.count <= 301)
        } while cursor != nil
        precondition(savedIDs == ["o1"] + (1...300).map { "saved-\($0)" })
        let imported = try await chat("106", "from", ["message": "saved-59", "limit": 81])
        precondition(imported.rows("rows").map { $0.text("id") } == Array(savedIDs[59...139]))
        let next = try await ask("messages", ["thread": "106", "cursor": imported.words("cursor")!, "limit": 80])
        precondition(next.rows("rows").map { $0.text("id") } == Array(savedIDs[140...219]))
        print("Demo history passed 301 newest-first messages and continuation after an anchored page")
        let unread = try await ask("threads", ["list": "unread", "limit": 40])
        let chats = unread.rows("rows").map { Chat($0, me: account) }
        precondition(chats.map(\.id) == ["101", "104"] && chats.map(\.unreadCount) == [1, 2])
        precondition(chats.map { $0.listSpot.firstUnread } == ["m9", "j1"])
        _ = try await ask("viewed", ["session": 0, "message": "m9", "thread": "101"])
        let after = try await ask("threads", ["list": "unread", "limit": 40])
        precondition(after.rows("rows").map { $0.text("id") } == ["104"])
        let gallery = try await chat("101", "gallery", ["tab": 0, "limit": 60])
        let photos = gallery.rows("rows").map { Message($0, me: account) }
        precondition(photos.map(\.id) == ["m6", "m5", "m4"])
        let target = chats[0].listSpot.showing(photos[2].id, reply: true)
        let original = try await chat(target.id, "from", ["message": target.jump!, "limit": 1])
        let message = Message(original.rows("rows")[0], me: account)
        precondition(message.id == "m4" && message.senderName == "Maya Chen" && message.kind.pictured)
        let info = try await chat(target.id, "info")
        precondition(Info(info).sendKind == 2 && !Info(info).held && target.replyOnOpen)
        var routes = ActionRoutes()
        for (thread, expected) in [("101", PendingAction.Route.encrypted), ("102", .plain), ("107", .unavailable)] {
            let row = try await chat(thread, "info")
            let name = SearchRecentChat(thread, info: row)?.name
            let expectedName = ["101": "Maya Chen", "102": "Weekend plans"][thread]
            precondition(name == expectedName, "Search destination does not match the saved inbox for \(thread)")
            routes.remember(Info(row), in: thread, pending: [])
            precondition(routes[thread]?.route == expected, "Wrong action route in demo thread " + thread)
        }
        let result = try await chat("102", "from", ["message": "g3", "limit": 41])
        let newer = try await chat("102", "newer", ["cursor": result.text("newer"), "limit": 40])
        let rows = newer.rows("rows").map { Message($0, me: account) }
        precondition(rows.map(\.id) == ["g6", "g5", "g4"])
        precondition(rows[0].readers.compactMap(\.name) == ["Noah Kim", "Alex Rivera"])
        let earlier = Message(result.rows("rows")[0], me: account)
        precondition(earlier.id == "g3" && earlier.delivery == "Seen by Noah Kim and Alex Rivera")
        let stickers = try await chat("", "sticker_recents", ["catalog_only": false, "favorites": [[String]]()])
        precondition(StickerHistory(stickers.rows("rows")).recent.map(\.pair) == [["103", "a5"]])
        print("Demo inbox passed Swift/C/Rust unread, gallery, action routes, reply target, reader names, paging and sticker checks")
    }
}
