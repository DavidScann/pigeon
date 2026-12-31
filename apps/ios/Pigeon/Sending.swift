import Foundation

/// Android's per-account send switch. An install with no saved choice keeps its existing ability to send.
enum Sending {
    static let off = "Nothing was sent. Turn on Allow sending in Settings first."

    static func key(_ account: String?) -> String? {
        guard let account, !account.isEmpty, account.utf8.count <= 32,
              account.utf8.allSatisfy({ (48...57).contains($0) }) else { return nil }
        return "allow_send." + account
    }

    static func allowed(_ account: String?, defaults: UserDefaults = .standard) -> Bool {
        guard let key = key(account) else { return false }
        return defaults.object(forKey: key) as? Bool ?? true
    }

    static func set(_ allowed: Bool, account: String, defaults: UserDefaults = .standard) {
        guard let key = key(account) else { return }
        defaults.set(allowed, forKey: key)
    }

    static func forget(_ account: String, defaults: UserDefaults = .standard) {
        guard let key = key(account) else { return }
        defaults.removeObject(forKey: key)
    }

    /// Mirror the shared connector's server-change gates, keeping reads, local changes and cleanup usable.
    static func requiresPermission(_ operation: String, _ fields: [String: Any?]) -> Bool {
        switch operation {
        case "settle_set": return fields["send"] as? Bool == true
        case "composing": return fields["active"] as? Bool == true
        case "activity": return fields["share"] as? Bool == true
        case "text", "large_emoji", "file", "listed_sticker", "copy_sticker", "location",
             "react", "edit", "unsend", "bump", "timer", "forward", "forward_text", "forward_file",
             "rename", "nickname", "quick_emoji", "theme", "photo", "add_people", "remove_person",
             "admin", "approval", "reset_invite", "leave", "delete_chat", "archive", "mark_unread",
             "mute", "accept", "block", "restrict", "pin", "share_contact", "unblock", "block_person",
             "unrestrict", "new_group", "vote", "new_poll", "add_option", "join", "new_chat",
             "story_react", "story_reply", "new_note", "new_story_photo", "delete_story", "set_active_status":
            return true
        default: return false
        }
    }
}
