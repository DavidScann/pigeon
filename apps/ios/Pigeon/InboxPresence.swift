import Foundation

/// Presence is received for people and also under their encrypted thread IDs.
/// Use only chats visible in this inbox and the identity supplied by the same snapshot.
struct InboxPresence: Equatable {
    let until: Date
    let last: Date?
    var person: String?

    func minutes(at now: Date) -> Int? {
        if until > now { return 0 }
        guard let last, last.timeIntervalSince1970 > 0 else { return nil }
        let age = now.timeIntervalSince(last)
        guard age.isFinite, age >= -60, age < 3600 else { return nil }
        return max(1, Int(age / 60))
    }
}

struct RecentContact: Identifiable, Equatable {
    let id: String
    let chat: Chat
    let minutes: Int

    var spoken: String {
        minutes == 0 ? "active now" : minutes == 1 ? "active 1 minute ago" : "active \(minutes) minutes ago"
    }

    static func visible(chats: [Chat], active: [String: InboxPresence], now: Date, enabled: Bool) -> [Self] {
        guard enabled, !active.isEmpty else { return [] }
        var seen = Set<String>(), present: [Self] = [], recent: [Self] = []
        for chat in chats where !chat.group {
            guard let state = active[chat.id], let minutes = state.minutes(at: now) else { continue }
            let person = state.person ?? chat.id
            guard !person.isEmpty, seen.insert(person).inserted else { continue }
            let contact = Self(id: person, chat: chat, minutes: minutes)
            if minutes == 0 { present.append(contact) } else { recent.append(contact) }
        }
        return Array((present + recent).prefix(40))
    }
}
