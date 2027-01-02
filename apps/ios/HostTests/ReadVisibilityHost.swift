import Foundation

// A real bridge or live inbox is never used by these regressions.
func pigeon_ask(_ pointer: UnsafePointer<UInt8>, _ length: Int) -> UnsafeMutablePointer<CChar>? {
    fatalError("Read visibility regressions must not call Rust")
}
func pigeon_free(_ pointer: UnsafeMutablePointer<CChar>) { fatalError("Unexpected bridge allocation") }
enum DrawnFace { static func alone(_ value: String) -> Bool { false } }
enum Toast { static func say(_ text: String) {} }

@MainActor final class ReadVisibilityOutbox {
    private(set) var rows: [Message] = []
    func read(_ rows: [Message]) { self.rows = rows }
}

/// Captures the app boundary; data loading, geometry decisions and receipt tasks remain production code.
@MainActor final class Model {
    struct Receipt: Equatable {
        let operation, account, thread, message: String
    }

    var account: String? = "generated-owner"
    var inbox = "/tmp/generated-read-visibility.sqlite"
    var accountGeneration = 1
    var accountBusy = false
    var hidden = false
    var foreground = true
    var shownThread = "generated-room"
    var chats: [Chat] = []
    var online = false
    var session: Int? = 1
    var encryption = "online"
    var shareReady = true
    func serverTheme(_ received: Int?, in thread: String) -> Int? { received }
    let outbox = ReadVisibilityOutbox()
    var saved: [Message] = []
    var beforeViewed: (() async -> Void)?
    var beforeMessages: (() async -> Void)?
    var beforeMessagePage: ((String?, Int) async -> Void)?
    var pageAnswer: ((String?, Int) -> (rows: [Message], cursor: String?)?)?
    var failMessages = false
    var beforeAsk: ((String, [String: Any?]) async -> Void)?
    var answer: ((String, [String: Any?]) -> Row)?
    private(set) var receipts: [Receipt] = []
    struct MessageRequest: Equatable { let cursor: String?; let limit: Int }
    private(set) var messageRequests: [MessageRequest] = []

    func messagePage(_ thread: String, cursor: String? = nil, limit: Int = Spot.pageSize) async -> (rows: [Message], cursor: String?)? {
        messageRequests.append(.init(cursor: cursor, limit: limit))
        let snapshot = saved
        if let beforeMessages { await beforeMessages() }
        if let beforeMessagePage { await beforeMessagePage(cursor, limit) }
        if failMessages { return nil }
        if let pageAnswer { return pageAnswer(cursor, limit) }
        let start: Int
        if let cursor {
            guard let at = snapshot.firstIndex(where: { $0.id == cursor }) else { return nil }
            start = at + 1
        } else { start = 0 }
        let rows = Array(snapshot.dropFirst(start).prefix(limit))
        return (rows, start + rows.count < snapshot.count ? rows.last?.id : nil)
    }

    func isCurrentAccount(_ generation: Int) -> Bool { account != nil && !accountBusy && accountGeneration == generation }
    func shows(_ thread: String) -> Bool { foreground && !hidden && shownThread == thread }

    func messages(_ thread: String, count: Int) async -> (rows: [Message], more: Bool)? {
        let snapshot = saved
        if let beforeMessages { await beforeMessages() }
        if failMessages { return nil }
        return (Array(snapshot.prefix(count)), snapshot.count > count)
    }

    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        if let beforeAsk { await beforeAsk(operation, fields) }
        if operation == "seen" {
            receipts.append(.init(operation: operation, account: account ?? "", thread: thread, message: fields["message"] as? String ?? ""))
        }
        if let answer { return answer(operation, fields) }
        return [:]
    }

    /// The existing Model API owns the viewed/opened pair and reevaluates its allowed hook after await.
    func viewed(_ thread: String, _ message: String, allowed: () -> Bool = { true }) async {
        guard let account, !accountBusy, !Task.isCancelled, allowed() else { return }
        let generation = accountGeneration
        receipts.append(.init(operation: "viewed", account: account, thread: thread, message: message))
        if let beforeViewed { await beforeViewed() }
        guard isCurrentAccount(generation), !Task.isCancelled, allowed() else { return }
        receipts.append(.init(operation: "opened", account: account, thread: thread, message: message))
    }
}

@MainActor final class ReadVisibilityPause {
    private var resumeRead: CheckedContinuation<Void, Never>?

    func pause() async {
        await withCheckedContinuation { continuation in
            resumeRead = continuation
        }
    }

    func started() async {
        for _ in 0..<10_000 {
            if resumeRead != nil { return }
            await Task.yield()
        }
        preconditionFailure("The synthetic bridge was never reached")
    }

    func release() { resumeRead?.resume(); resumeRead = nil }
}
