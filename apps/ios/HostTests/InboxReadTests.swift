import Foundation

enum DrawnFace { static func alone(_ value: String) -> Bool { false } }
@MainActor enum ChatShortcuts { static func refresh(_ model: Model) {} }

@MainActor enum Engine {
    enum Failure: Error { case read }
    static var responses: [Row?] = []
    static var beforeAnswer: (() async -> Void)?
    static func ask(_ question: Row) async throws -> Row {
        precondition(!responses.isEmpty)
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
        let wrong = await model.messages("correct", count: 1)
        let right = await model.messages("correct", count: 1)
        precondition(wrong == nil && right?.rows.first?.id == "2")
        print("Inbox reads passed initial sync, retry, stale read, account boundary and wrong-thread checks")
    }
}
