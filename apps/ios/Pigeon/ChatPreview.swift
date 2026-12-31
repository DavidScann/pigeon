import Foundation

/// A bounded, saved-only view of a chat. It never opens a Conversation or asks for attachment data.
enum ChatPreview {
    static let limit = 30

    struct Scope: Hashable {
        let account, inbox, thread: String
        let group: Bool

        init?(account: String?, inbox: String, thread: String, group: Bool) {
            guard let account, !account.isEmpty, !inbox.isEmpty, !thread.isEmpty else { return nil }
            self.account = account
            self.inbox = inbox
            self.thread = thread
            self.group = group
        }
    }

    struct Entry: Identifiable, Equatable {
        let id, text: String
        let author: String?
        let own, event: Bool
        let at: Date?
    }

    struct Request: Equatable {
        let scope: Scope
        fileprivate let token: UUID

        /// This bridge operation only reads the local inbox. In particular, it has no live session.
        var question: [String: Any] {
            ["op": "messages", "inbox": scope.inbox, "account": scope.account,
             "thread": scope.thread, "limit": ChatPreview.limit]
        }
    }

    enum Phase: Equatable {
        case loading, empty, unavailable, hidden
        case messages([Entry])
    }

    /// Request tickets also distinguish two readings of the same chat, including a close and reopen.
    struct State {
        private var request: Request?
        private var scope: Scope?
        private var phase: Phase = .loading

        mutating func begin(_ scope: Scope?, allowed: Bool) -> Request? {
            request = nil
            self.scope = scope
            guard allowed else { phase = .hidden; return nil }
            guard let scope else { phase = .unavailable; return nil }
            let next = Request(scope: scope, token: UUID())
            request = next
            phase = .loading
            return next
        }

        @discardableResult
        mutating func finish(_ ticket: Request, entries: [Entry]?, current: Scope?, allowed: Bool) -> Bool {
            guard allowed, ticket == request, ticket.scope == current else { return false }
            request = nil
            if let entries { phase = entries.isEmpty ? .empty : .messages(entries) }
            else { phase = .unavailable }
            return true
        }

        mutating func clear() {
            request = nil
            scope = nil
            phase = .loading
        }

        /// Mask synchronously during a lock or account change, before the next view task can run.
        func shown(in current: Scope?, allowed: Bool) -> Phase {
            guard allowed else { return .hidden }
            guard let current else { return .unavailable }
            return current == scope ? phase : .loading
        }
    }

    enum Failure: Error { case invalidAnswer }

    static func read(_ request: Request, using ask: ([String: Any]) async throws -> [String: Any]) async throws -> [Entry] {
        try Task.checkCancellation()
        let answer = try await ask(request.question)
        try Task.checkCancellation()
        guard let rows = answer["rows"] as? [[String: Any]] else { throw Failure.invalidAnswer }
        return entries(rows, in: request.scope)
    }

    /// The bridge supplies newest first; a preview reads downward toward the latest message.
    static func entries(_ rows: [[String: Any]], in scope: Scope) -> [Entry] {
        var found: [Entry] = [], ids = Set<String>()
        for row in rows {
            guard let id = row["id"] as? String, !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  row["thread"] as? String == scope.thread, ids.insert(id).inserted else { continue }
            let own = row["sender"] as? String == scope.account, event = row["event"] as? Bool == true
            let name = (row["sender_name"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let author = !scope.group || event ? nil : own ? "You" : name.isEmpty ? "Messenger user" : bounded(name, at: 100)
            let milliseconds = (row["at"] as? NSNumber)?.doubleValue ?? 0
            let date = milliseconds.isFinite && milliseconds > 0 && milliseconds <= 253_402_300_799_999
                ? Date(timeIntervalSince1970: milliseconds / 1000) : nil
            found.append(Entry(id: id, text: text(row), author: author, own: own, event: event, at: date))
            if found.count == limit { break }
        }
        return found.reversed()
    }

    private static func text(_ row: [String: Any]) -> String {
        // Bodies of removed and ephemeral attachments must never appear, even if still saved.
        if row["unsent"] as? Bool == true { return "Unsent a message" }
        let body = (row["body"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        switch row["kind"] as? String ?? "Text" {
        case "Text":
            if !body.isEmpty { return bounded(body, at: 1_000) }
            return row["card"] as? [String: Any] != nil ? "Link" : row["event"] as? Bool == true ? "Chat updated" : "Message"
        case "Image", "Camera": return "Photo"
        case "Video": return "Video"
        case "Voice": return "Voice message"
        case "Audio": return "Audio"
        case "Document": return "File"
        case "Sticker": return "Sticker"
        case "Gif": return "GIF"
        case "Location": return "Location"
        case "LiveLocation": return "Live location"
        case "Contact": return "Contact"
        case "Poll": return "Poll"
        case "Invite": return "Group invite"
        case "Bumped": return "Bumped a message"
        case "ViewOnce", "OncePhoto", "OnceVideo", "ReplayPhoto", "ReplayVideo": return "View once message"
        case "ViewedPhoto", "ViewedVideo": return "Opened"
        default: return "Attachment"
        }
    }

    private static func bounded(_ text: String, at limit: Int) -> String {
        let prefix = text.prefix(limit)
        return prefix.endIndex == text.endIndex ? text : String(prefix) + "…"
    }
}
