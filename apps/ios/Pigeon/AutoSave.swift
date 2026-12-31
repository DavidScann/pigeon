import CoreFoundation
import Foundation

/// Cheap photo-specific filtering. The inbox remains the authority for timers, folders and unsends.
enum AutoSave {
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
