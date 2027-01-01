import Foundation
import CoreFoundation

/// Notification rules without UIKit, so the same decisions can be checked on a host.
struct NoticePrivacy: Equatable {
    let enabled: Bool
    let previews: Bool
    let lockEnabled: Bool
    let locked: Bool
    var sendingAllowed = true

    var content: Bool { previews && !locked }
    // A device unlock required by iOS does not authenticate Pigeon's own app lock.
    var actions: Bool { enabled && content && !lockEnabled && sendingAllowed }
    // A scheduled request can fire while this process is suspended and cannot redact it.
    var reminderContent: Bool { content && !lockEnabled }

    func accepts(_ owner: String?, current: String?, action: Bool) -> Bool {
        guard let owner, !owner.isEmpty, owner == current else { return false }
        return !action || actions
    }
}

enum NoticeIdentity {
    static func make(account: String, kind: String, id: String, sender: String? = nil) -> String {
        let parts = ["pigeon", encode(account), kind, encode(id)] + (sender.map { [encode($0)] } ?? [])
        return parts.joined(separator: ":")
    }

    private static func encode(_ value: String) -> String { Data(value.utf8).base64EncodedString() }
}

struct NoticeMessage: Equatable {
    let id: String, thread: String, sender: String, body: String, kind: String
    let at: UInt64
    let expires: UInt64?
    let title: String?, name: String?
    let muted: Bool, forViewer: Bool

    init?(_ row: [String: Any]) {
        guard let id = NoticePlanner.words(row["id"]), let thread = NoticePlanner.words(row["thread"]),
              let sender = NoticePlanner.words(row["sender"]), let at = NoticePlanner.number(row["at"]) else { return nil }
        self.id = id; self.thread = thread; self.sender = sender; self.at = at
        body = row["body"] as? String ?? ""
        kind = row["kind"] as? String ?? "Other"
        expires = NoticePlanner.number(row["expires_ms"])
        title = NoticePlanner.words(row["title"]); name = NoticePlanner.words(row["sender_name"])
        muted = row["muted"] as? Bool ?? false
        forViewer = row["for_viewer"] as? Bool ?? false
    }
}

struct NoticeReaction: Equatable {
    let seq: UInt64
    let message: String, thread: String, sender: String, body: String
    let at: UInt64
    let title: String?, name: String?
    let muted: Bool

    init?(_ row: [String: Any]) {
        guard let seq = NoticePlanner.number(row["seq"]), seq > 0, let at = NoticePlanner.number(row["at"]),
              let message = NoticePlanner.words(row["message"]), let thread = NoticePlanner.words(row["thread"]),
              let sender = NoticePlanner.words(row["sender"]), NoticePlanner.words(row["emoji"]) != nil,
              let body = NoticePlanner.words(row["body"]) else { return nil }
        self.seq = seq; self.at = at; self.message = message; self.thread = thread; self.sender = sender; self.body = body
        title = NoticePlanner.words(row["title"]); name = NoticePlanner.words(row["sender_name"])
        muted = row["muted"] as? Bool ?? false
    }
}

struct NoticeReactions {
    let startedAt: UInt64
    private(set) var after: UInt64?

    init(startedAt: UInt64) { self.startedAt = startedAt }

    func since(_ now: UInt64) -> UInt64 { max(startedAt, now > NoticePlanner.reactionAge ? now - NoticePlanner.reactionAge : 0) }

    mutating func consume(head: UInt64, rows: [NoticeReaction], account: String, now: UInt64) -> [NoticeReaction] {
        let previous = after
        after = max(after ?? 0, head)
        guard let previous else { return [] }
        var seen = Set<UInt64>()
        return rows.filter { $0.seq > previous && $0.seq <= head && $0.sender != account && $0.at >= since(now) && seen.insert($0.seq).inserted }
    }
}

enum NoticePlanner {
    static let messageAge: UInt64 = 24 * 60 * 60 * 1_000
    static let reactionAge: UInt64 = 10 * 60 * 1_000
    static let maxPosted = 264

    static func since(began: UInt64, now: UInt64) -> UInt64 { max(began, now > messageAge ? now - messageAge : 0) }

    /// The old cursor included a message ID tie-breaker. Starting strictly after its millisecond
    /// avoids replaying that already announced timestamp when moving to an arrival-row cursor.
    static func legacySince(_ timestamp: Double?) -> UInt64? {
        guard let timestamp, timestamp.isFinite, timestamp >= 0, timestamp < Double(Int64.max) else { return nil }
        return UInt64(timestamp) + 1
    }

    static func audible(muted: Bool, localMute: Bool, forViewer: Bool = false, mentionsWhenMuted: Bool = false) -> Bool {
        !(muted || localMute) || (forViewer && mentionsWhenMuted)
    }

    static func messages(_ rows: [NoticeMessage], account: String, since: UInt64, now: UInt64) -> [NoticeMessage] {
        var seen = Set<String>()
        return rows.filter { $0.sender != account && $0.at >= since && ($0.expires == nil || $0.expires! > now) && seen.insert($0.id).inserted }
    }

    static func words(_ value: Any?) -> String? { (value as? String).flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0 } }

    static func number(_ value: Any?) -> UInt64? {
        guard let value = value as? NSNumber, CFGetTypeID(value) != CFBooleanGetTypeID(),
              value.doubleValue.isFinite, value.doubleValue >= 0, value.doubleValue <= Double(Int64.max),
              value.doubleValue.rounded(.towardZero) == value.doubleValue else { return nil }
        return value.uint64Value
    }
}
