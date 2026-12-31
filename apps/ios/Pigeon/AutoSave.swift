import CoreFoundation
import Foundation

/// Cheap photo-specific filtering. The inbox remains the authority for timers, folders and unsends.
enum AutoSave {
    enum Result { case saved, retry, skipped }
    static let maxPending = 128, maxRecent = 256

    /// Only identifiers and the eligibility timestamp survive a refresh, never message bodies or URLs.
    struct Photo: Codable, Equatable {
        let id: String, thread: String
        let at: UInt64
        func matches(_ other: Photo) -> Bool { id == other.id && thread == other.thread }
        var row: [String: Any] { ["id": id, "thread": thread, "kind": "Image", "at": NSNumber(value: at)] }
    }

    struct Queue: Codable, Equatable {
        let account: String, since: UInt64
        var after: UInt64
        var pending: [Photo] = [], recent: [Photo] = []

        init(account: String, since: UInt64) { self.account = account; self.since = since; after = since }

        func scoped(account: String, since: UInt64) -> Queue {
            guard self.account == account else { return Queue(account: account, since: since) }
            var next = self.since == since ? self : Queue(account: account, since: since)
            next.after = max(after, since)
            next.recent = Array(recent.suffix(AutoSave.maxRecent))
            next.pending = Array(next.pending.filter { photo in
                !photo.id.isEmpty && !photo.thread.isEmpty && photo.at >= max(next.after, since)
                    && !next.recent.contains(where: { $0.matches(photo) })
            }.suffix(AutoSave.maxPending))
            return next
        }

        mutating func append(_ rows: [[String: Any]]) {
            for row in rows where AutoSave.wanted(row, account: account, since: max(since, after)) {
                guard let id = row["id"] as? String, let thread = row["thread"] as? String,
                      let at = AutoSave.number(row["at"]) else { continue }
                let photo = Photo(id: id, thread: thread, at: at)
                guard !pending.contains(where: { $0.matches(photo) }), !recent.contains(where: { $0.matches(photo) }) else { continue }
                pending.append(photo)
            }
            pending = Array(pending.suffix(AutoSave.maxPending))
        }

        mutating func finish(_ photo: Photo, _ result: Result) {
            guard result != .retry else { return }
            pending.removeAll { $0.matches(photo) }
            if result == .saved {
                recent.removeAll { $0.matches(photo) }
                recent.append(photo)
                recent = Array(recent.suffix(AutoSave.maxRecent))
            }
        }

        mutating func discard(before now: UInt64) { pending = []; after = max(after, since, now) }
    }

    static func wanted(_ row: [String: Any], account: String, since: UInt64) -> Bool {
        guard row["kind"] as? String == "Image", row["unsent"] as? Bool != true, row["unsaved"] as? Bool != true,
              row["event"] as? Bool != true, row["expires_ms"] == nil || row["expires_ms"] is NSNull,
              let id = row["id"] as? String, !id.isEmpty, let thread = row["thread"] as? String, !thread.isEmpty,
              let sender = row["sender"] as? String, !sender.isEmpty, sender != account, let at = number(row["at"]) else { return false }
        return at >= since
    }

    /// Android automatically saves JPEG, PNG and WebP, excluding GIFs and video files.
    static func still(_ mime: String, ending: String?) -> Bool {
        ["image/jpeg", "image/png", "image/webp"].contains(mime) && ["jpg", "png", "webp"].contains(ending ?? "")
    }

    static func milliseconds() -> UInt64 { UInt64(max(0, Date().timeIntervalSince1970 * 1_000)) }

    static func number(_ value: Any?) -> UInt64? {
        guard let value = value as? NSNumber, CFGetTypeID(value) != CFBooleanGetTypeID(), value.doubleValue.isFinite,
              value.doubleValue >= 0, value.doubleValue < Double(Int64.max),
              value.doubleValue.rounded(.towardZero) == value.doubleValue else { return nil }
        return value.uint64Value
    }
}

/// PhotoKit may accept an empty change block. That is not a successful export.
final class AutoSaveCommit: @unchecked Sendable {
    private let lock = NSLock()
    private var created = false
    func mark() { lock.lock(); defer { lock.unlock() }; created = true }
    var made: Bool { lock.lock(); defer { lock.unlock() }; return created }
}

/// Both sides of every suspension must still belong to the same opt-in, account and unlocked device.
@MainActor struct AutoSaveGuard {
    let current: @MainActor () -> Bool
    let eligible: @MainActor () async -> Bool

    func allows() async -> Bool {
        guard !Task.isCancelled, current() else { return false }
        let allowed = await eligible()
        return allowed && !Task.isCancelled && current()
    }

    /// PhotoKit executes its changes on a private queue. Check on main again before creating an asset.
    nonisolated func mayCommit() -> Bool {
        if Thread.isMainThread { return MainActor.assumeIsolated { current() } }
        return DispatchQueue.main.sync { current() }
    }
}
