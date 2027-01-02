import Foundation

enum DrawnFace { static func alone(_ value: String) -> Bool { false } }
@MainActor enum ChatShortcuts {
    static var refreshes = 0
    static func refresh(_ model: Model) { refreshes += 1 }
}

@MainActor enum Engine {
    enum Failure: Error { case read }
    static var responses: [Row?] = []
    static var requests: [Row] = []
    static var beforeAnswer: (() async -> Void)?
    static func ask(_ question: Row) async throws -> Row {
        precondition(!responses.isEmpty)
        requests.append(question)
        let answer = responses.removeFirst()
        if let before = beforeAnswer { beforeAnswer = nil; await before() }
        guard let answer else { throw Failure.read }
        return answer
    }
    static func now(_ question: Row) -> Row { [:] }
}

@MainActor final class Model {
    var account: String? = "99"
    var life = 1
    var accountBusy = false, inboxReadFailed = false, loaded = false
    var cursor: String?
    var chats: [Chat] = []
    var inbox = "synthetic", phase = "starting"
    var online: Bool { phase == "live" }
    var inboxRead = UUID()
    var inboxPaging: UUID?
    func ask(_ name: String, _ fields: Row) async throws -> Row {
        precondition(name == "older_chats")
        return try await Engine.ask(fields)
    }
    func isCurrentAccount(_ generation: Int) -> Bool { generation == life && !accountBusy && account != nil }
    func refresh() async { await readChats(keeping: 40) }
    // Production methods
}

@main @MainActor enum TestInboxRead {
    static func main() async {
        let model = Model()
        func rows(_ id: String) -> Row { ["rows": [["id": id, "name": "Example"]]] }
        Engine.responses = [nil, nil, rows("1"), nil, ["rows": "invalid"], rows("2")]
        await model.refresh()
        precondition(!model.inboxReadFailed && !model.loaded)
        model.phase = "live"
        await model.refresh()
        precondition(model.inboxReadFailed && !model.loaded)
        await model.refresh()
        precondition(model.loaded && !model.inboxReadFailed && model.chats.first?.id == "1")
        for _ in 0..<2 {
            await model.refresh()
            precondition(model.inboxReadFailed && model.chats.first?.id == "1")
        }
        await model.refresh()
        precondition(!model.inboxReadFailed && model.chats.first?.id == "2")
        Engine.responses = [nil, rows("3")]
        Engine.beforeAnswer = { await model.refresh() }
        await model.refresh()
        precondition(!model.inboxReadFailed && model.chats.first?.id == "3")
        Engine.responses = [rows("4")]
        Engine.beforeAnswer = { model.life += 1 }
        await model.refresh()
        precondition(model.chats.first?.id == "3")
        Engine.responses = [["rows": [["thread": "wrong", "id": "1"]]], ["rows": [["thread": "correct", "id": "2"]]]]
        let wrong = await model.messagePage("correct", limit: 1)
        let right = await model.messagePage("correct", limit: 1)
        precondition(wrong == nil && right?.rows.first?.id == "2")
        Engine.responses = [
            ["rows": [["thread": "correct", "id": "3"]], "cursor": "next"],
            ["rows": [["thread": "correct", "id": "2"]], "cursor": "next"],
            ["rows": [Row](), "cursor": "more"],
            ["rows": [["thread": "correct", "id": "1"]]]
        ]
        let first = await model.messagePage("correct")
        precondition(first?.cursor == "next" && Engine.requests.last?.number("limit") == 60)
        let repeating = await model.messagePage("correct", cursor: first?.cursor, limit: 80)
        precondition(repeating == nil && Engine.requests.last?.words("cursor") == "next")
        let empty = await model.messagePage("correct")
        precondition(empty == nil)
        Engine.beforeAnswer = { model.life += 1 }
        let stale = await model.messagePage("correct")
        precondition(stale == nil)
        for limit in [0, 101] {
            let invalid = await model.messagePage("correct", limit: limit)
            precondition(invalid == nil)
        }
        let refreshes = ChatShortcuts.refreshes
        Engine.responses = [rows("3"), ["rows": [["id": "3"], ["id": "4"]], "cursor": "last"]]
        await model.refresh()
        precondition(ChatShortcuts.refreshes == refreshes, "An unchanged sync leaves shortcuts alone")
        model.cursor = "older"
        let edge = model.chats.last!
        Engine.beforeAnswer = { await model.moreChats(after: edge) }
        await model.moreChats(after: edge)
        precondition(Engine.requests.last?.words("cursor") == "older" && Engine.responses.isEmpty)
        precondition(model.chats.map(\.id) == ["3", "4"] && model.cursor == "last")
        Engine.responses = [rows("5"), rows("6")]
        Engine.beforeAnswer = { await model.refresh() }
        await model.moreChats(after: model.chats.last!)
        precondition(model.chats.map(\.id) == ["6"] && model.cursor == nil, "Refresh wins over stale scroll")
        print("Inbox reads passed sync, retry, account and cursor guards, unchanged shortcuts and coalesced scrolling")
    }
}
