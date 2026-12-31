import Foundation

/// Runs the production preview reader, projection and request state with generated rows only.
@main struct ChatPreviewTests {
    private static var checks = 0
    private static let scope = ChatPreview.Scope(account: "generated-account", inbox: "/tmp/generated-preview.sqlite", thread: "room", group: true)!

    private struct Failed: Error, CustomStringConvertible { let description: String }

    private static func expect(_ value: @autoclosure () -> Bool, _ description: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failed(description: "Line \(line): \(description)") }
    }

    private static func row(_ id: String, kind: String = "Text", body: String = "Saved words", sender: String = "generated-person",
                            name: String = "Generated Person", thread: String = "room") -> [String: Any] {
        ["id": id, "thread": thread, "sender": sender, "sender_name": name, "kind": kind, "body": body, "at": 1_800_000_000_000]
    }

    static func main() async throws {
        try projection()
        try attachments()
        try lifecycle()
        try await savedReader()
        try await cancelledReads()
        print("Chat preview: \(checks) regression checks passed")
    }

    private static func projection() throws {
        let rows = ChatPreview.entries([row("new", body: "Newest"), row("old", body: "Older")], in: scope)
        try expect(rows.map(\.id) == ["old", "new"], "saved newest-first rows display in chronological order")
        try expect(rows.last?.text == "Newest", "the latest saved message is at the bottom")
        try expect(rows.first?.author == "Generated Person", "incoming group messages name their author")
        try expect(rows.first?.at == Date(timeIntervalSince1970: 1_800_000_000), "bridge milliseconds become a timestamp")

        let authors = ChatPreview.entries([row("own", sender: scope.account), row("missing", name: " ")], in: scope)
        try expect(authors.last?.own == true && authors.last?.author == "You", "outgoing group messages identify the account")
        try expect(authors.first?.author == "Messenger user", "missing group authors have a safe fallback")
        let direct = ChatPreview.Scope(account: scope.account, inbox: scope.inbox, thread: scope.thread, group: false)!
        try expect(ChatPreview.entries([row("dm")], in: direct).first?.author == nil, "direct chats do not add group author headers")

        var event = row("event", body: "Generated Person renamed the group")
        event["event"] = true
        let eventEntry = ChatPreview.entries([event], in: scope).first!
        try expect(eventEntry.event && eventEntry.author == nil && eventEntry.text == event["body"] as? String, "events remain centered text without an author bubble")

        var unsent = row("unsent", body: "REMOVED WORDS MUST NOT APPEAR")
        unsent["unsent"] = true
        unsent["card"] = ["title": "REMOVED CARD", "url": "https://example.invalid/removed"]
        try expect(ChatPreview.entries([unsent], in: scope).first?.text == "Unsent a message", "removed content and link metadata are not exposed")

        var card = row("card", body: "")
        card["card"] = ["title": "Generated link", "url": "https://example.invalid", "picture": true]
        try expect(ChatPreview.entries([card], in: scope).first?.text == "Link", "a link-only row uses a label without loading its picture")
        let literal = "[generated](https://example.invalid) **literal**"
        try expect(ChatPreview.entries([row("literal", body: literal)], in: scope).first?.text == literal, "saved text remains literal text")
        try expect(ChatPreview.entries([row("empty", body: " ")], in: scope).first?.text == "Message", "a blank saved message has a visible fallback")

        var future = row("new-kind")
        future["kind"] = "FutureAttachment"
        try expect(ChatPreview.entries([future], in: scope).first?.text == "Attachment", "unknown attachment kinds cannot expose opaque bodies")
        var legacy = row("legacy", body: "Legacy text")
        legacy.removeValue(forKey: "kind")
        try expect(ChatPreview.entries([legacy], in: scope).first?.text == "Legacy text", "old text rows without a kind still display")

        var invalidTime = row("invalid-time")
        invalidTime["at"] = Double.infinity
        try expect(ChatPreview.entries([invalidTime], in: scope).first?.at == nil, "invalid timestamps cannot reach the date formatter")
        invalidTime["at"] = 1e100
        try expect(ChatPreview.entries([invalidTime], in: scope).first?.at == nil, "finite but unformattable dates are also omitted")
        let emoji = String(repeating: "🧑🏽‍🚀", count: 1_050)
        let bounded = ChatPreview.entries([row("long", body: emoji, name: String(repeating: "x", count: 120))], in: scope).first!
        try expect(bounded.text == String(emoji.prefix(1_000)) + "…", "large bodies are bounded without splitting graphemes")
        try expect(bounded.author?.count == 101, "large author names are bounded")

        let many = (0..<45).map { row("message-\($0)") }
        let recent = ChatPreview.entries([row("foreign", thread: "other-room"), row(" ")] + many + [many[0]], in: scope)
        try expect(recent.count == ChatPreview.limit, "only 30 valid recent saved messages are retained")
        try expect(recent.first?.id == "message-29" && recent.last?.id == "message-0", "the bounded page retains the newest messages")
        let duplicates = ChatPreview.entries([row("one", body: "Latest copy"), row("one", body: "Older copy"), [:], row("two", thread: "another")], in: scope)
        try expect(duplicates.count == 1 && duplicates.first?.text == "Latest copy", "duplicate, malformed and cross-chat rows never leak into the preview")

        var receipt = row("receipt")
        receipt["seen"] = true
        receipt["delivered"] = true
        receipt["seen_by"] = "Private Reader"
        receipt["readers"] = [["id": "private-reader", "name": "Private Reader"]]
        try expect(ChatPreview.entries([receipt], in: scope) == ChatPreview.entries([row("receipt")], in: scope), "receipts never affect preview content")
    }

    private static func attachments() throws {
        let labels = ["Image": "Photo", "Camera": "Photo", "Video": "Video", "Voice": "Voice message",
                      "Audio": "Audio", "Document": "File", "Sticker": "Sticker", "Gif": "GIF",
                      "Location": "Location", "LiveLocation": "Live location", "Contact": "Contact", "Poll": "Poll",
                      "Invite": "Group invite", "Bumped": "Bumped a message", "Other": "Attachment",
                      "ViewOnce": "View once message", "OncePhoto": "View once message", "OnceVideo": "View once message",
                      "ReplayPhoto": "View once message", "ReplayVideo": "View once message",
                      "ViewedPhoto": "Opened", "ViewedVideo": "Opened"]
        for (kind, label) in labels {
            let entry = ChatPreview.entries([row(kind, kind: kind, body: "OPAQUE ATTACHMENT DATA")], in: scope).first!
            try expect(entry.text == label, "\(kind) uses a safe attachment label")
        }
    }

    private static func lifecycle() throws {
        var state = ChatPreview.State()
        try expect(state.shown(in: scope, allowed: true) == .loading, "a new preview starts loading")
        let old = state.begin(scope, allowed: true)!
        let newer = state.begin(scope, allowed: true)!
        let rows = ChatPreview.entries([row("saved")], in: scope)
        try expect(!state.finish(old, entries: rows, current: scope, allowed: true), "a superseded result for the same chat is ignored")
        try expect(state.finish(newer, entries: rows, current: scope, allowed: true), "the current result is accepted")
        try expect(state.shown(in: scope, allowed: true) == .messages(rows), "accepted messages are shown")
        try expect(!state.finish(newer, entries: [], current: scope, allowed: true), "a finished ticket cannot be replayed")
        try expect(state.shown(in: scope, allowed: false) == .hidden, "locking masks loaded content synchronously")

        let otherAccount = ChatPreview.Scope(account: "second-generated-account", inbox: "/tmp/second-generated.sqlite", thread: "room", group: true)!
        try expect(state.shown(in: otherAccount, allowed: true) == .loading, "an account change masks old loaded messages synchronously")
        try expect(state.shown(in: nil, allowed: true) == .unavailable, "sign-out masks loaded content synchronously")
        let inflight = state.begin(scope, allowed: true)!
        try expect(!state.finish(inflight, entries: rows, current: otherAccount, allowed: true), "an account change rejects an in-flight result")
        let otherThread = ChatPreview.Scope(account: scope.account, inbox: scope.inbox, thread: "second-room", group: true)!
        try expect(!state.finish(inflight, entries: rows, current: otherThread, allowed: true), "a different chat rejects an in-flight result")
        let otherInbox = ChatPreview.Scope(account: scope.account, inbox: "/tmp/reopened-generated.sqlite", thread: scope.thread, group: true)!
        try expect(!state.finish(inflight, entries: rows, current: otherInbox, allowed: true), "a reopened account store rejects an in-flight result")
        try expect(!state.finish(inflight, entries: rows, current: scope, allowed: false), "a lock rejects an in-flight result")
        try expect(state.begin(scope, allowed: false) == nil, "a locked preview never starts a read")
        try expect(!state.finish(inflight, entries: rows, current: scope, allowed: true), "unlocking cannot revive a pre-lock request")

        let unlocked = state.begin(scope, allowed: true)!
        state.clear()
        try expect(!state.finish(unlocked, entries: rows, current: scope, allowed: true), "dismissal rejects late results")
        let reopened = state.begin(scope, allowed: true)!
        try expect(!state.finish(unlocked, entries: rows, current: scope, allowed: true), "reopening the same chat still rejects the old request")
        try expect(state.finish(reopened, entries: [], current: scope, allowed: true), "an empty saved page completes")
        try expect(state.shown(in: scope, allowed: true) == .empty, "empty history has its own state")
        let failed = state.begin(scope, allowed: true)!
        state.finish(failed, entries: nil, current: scope, allowed: true)
        try expect(state.shown(in: scope, allowed: true) == .unavailable, "a failed read is not misreported as empty")
        try expect(state.begin(nil, allowed: true) == nil, "there is no read after sign-out")
        try expect(ChatPreview.Scope(account: nil, inbox: scope.inbox, thread: scope.thread, group: false) == nil, "a signed-out scope is invalid")
        try expect(ChatPreview.Scope(account: "", inbox: scope.inbox, thread: scope.thread, group: false) == nil, "an empty account is invalid")
        try expect(ChatPreview.Scope(account: scope.account, inbox: "", thread: scope.thread, group: false) == nil, "an unopened inbox is invalid")
        try expect(ChatPreview.Scope(account: scope.account, inbox: scope.inbox, thread: "", group: false) == nil, "an empty chat is invalid")
    }

    private static func savedReader() async throws {
        var state = ChatPreview.State()
        let request = state.begin(scope, allowed: true)!
        var questions: [[String: Any]] = []
        let entries = try await ChatPreview.read(request) { question in
            questions.append(question)
            return ["rows": [row("read")], "cursor": "older-saved-page"]
        }
        try expect(questions.count == 1, "a preview reads one saved page without following history")
        let question = questions[0]
        try expect(Set(question.keys) == Set(["op", "inbox", "account", "thread", "limit"]), "no session, receipt, media or mutation fields enter the bridge request")
        try expect(question["op"] as? String == "messages" && question["limit"] as? Int == 30, "only the bounded local messages operation is requested")
        try expect(question["account"] as? String == scope.account && question["inbox"] as? String == scope.inbox && question["thread"] as? String == scope.thread, "the request uses its captured account, inbox and chat")
        try expect(entries.first?.id == "read", "the production reader projects the bridge response")
        do {
            _ = try await ChatPreview.read(request) { _ in ["cursor": "invalid-page"] }
            throw Failed(description: "Malformed pages must fail")
        } catch ChatPreview.Failure.invalidAnswer { checks += 1 }
        do {
            _ = try await ChatPreview.read(request) { _ in throw Failed(description: "generated read error") }
            throw Failed(description: "Read errors must propagate")
        } catch let error as Failed {
            try expect(error.description == "generated read error", "the reader preserves storage errors")
        }
    }

    private actor PausedRead {
        private var answer: CheckedContinuation<[String: Any], Never>?
        private var started: CheckedContinuation<Void, Never>?

        func read(_ question: [String: Any]) async -> [String: Any] {
            await withCheckedContinuation { continuation in
                answer = continuation
                started?.resume()
                started = nil
            }
        }

        func waitUntilStarted() async {
            if answer != nil { return }
            await withCheckedContinuation { started = $0 }
        }

        func release() {
            answer?.resume(returning: ["rows": [ChatPreviewTests.row("late")]])
            answer = nil
        }
    }

    private static func cancelledReads() async throws {
        var state = ChatPreview.State()
        let request = state.begin(scope, allowed: true)!
        let paused = PausedRead()
        let task = Task { try await ChatPreview.read(request) { await paused.read($0) } }
        await paused.waitUntilStarted()
        task.cancel()
        await paused.release()
        do {
            _ = try await task.value
            throw Failed(description: "A cancelled read must not return saved content")
        } catch is CancellationError { checks += 1 }

        let alreadyCancelled = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await ChatPreview.read(request) { _ in throw Failed(description: "A cancelled task reached the bridge") }
        }
        do {
            _ = try await alreadyCancelled.value
            throw Failed(description: "A pre-cancelled read must fail")
        } catch is CancellationError { checks += 1 }
    }
}
