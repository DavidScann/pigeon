import Foundation

/// Values that can be exercised without devices, accounts, sockets or media frameworks.
struct CallOrigin: Hashable {
    let account: String
    let inbox: String
    let session: Int
}

enum CallPhase: Equatable {
    case incoming, preparing, ringing, connecting, talking, reconnecting
    case ended(String)

    var ended: Bool { if case .ended = self { return true }; return false }
    var words: String {
        switch self {
        case .incoming: return "Incoming call"
        case .preparing: return "Starting call…"
        case .ringing: return "Ringing…"
        case .connecting: return "Connecting…"
        case .talking: return "Connected"
        case .reconnecting: return "Reconnecting…"
        case .ended(let reason): return reason
        }
    }

    /// Late news can never restart a terminated session.
    func receiving(_ event: Int, incoming: Bool) -> CallPhase {
        guard !ended else { return self }
        switch event {
        case 1, 2: return incoming || self == .talking || self == .reconnecting ? self : .ringing
        case 3: return .ended("This call needs Messenger.")
        case 4: return incoming || self == .talking || self == .reconnecting ? self : .connecting
        case 5: return incoming ? self : .talking
        case 6: return incoming ? self : .reconnecting
        case 10: return .ended("Call ended")
        case 11: return .ended("Call answered or declined on another device")
        case 12: return .ended("Connection lost")
        case 13: return .ended("Couldn’t verify the other device. Try Messenger.")
        case 14: return .ended("Couldn’t connect. Try Messenger.")
        case 15: return .ended("No answer")
        default: return self
        }
    }
}

struct CallRing: Equatable {
    let token: String
    let thread: String
    let video: Bool
    let until: Date

    struct Key: Hashable {
        let origin: CallOrigin
        let token: String
    }

    func key(in origin: CallOrigin) -> Key { Key(origin: origin, token: token) }

    init?(_ status: [String: Any], now: Date = Date()) {
        let row = status["e2ee"] as? [String: Any] ?? status
        guard let token = row["call_token"] as? String, !token.isEmpty, token.count <= 16,
              token.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
              let ms = row["call_until_ms"] as? Double, ms.isFinite else { return nil }
        let until = Date(timeIntervalSince1970: ms / 1000)
        guard until > now else { return nil }
        self.token = token
        thread = row["call_thread"] as? String ?? ""
        video = row["video_call"] as? Bool ?? false
        self.until = until
    }
}

/// A second offer is information only. It never owns a native handle or media.
struct CallWaitingOffer: Equatable {
    let origin: CallOrigin
    let ring: CallRing

    func isCurrent(in origin: CallOrigin?, at now: Date) -> Bool { self.origin == origin && ring.until > now }
}

/// Exact recipients shown by a confirmation. Later membership changes cannot expand this list.
struct CallInviteConfirmation: Equatable {
    let id = UUID()
    let callID: UUID
    let origin: CallOrigin
    let people: [String]
}

enum CallInvitePolicy {
    static let limit = 50

    static func identifier(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.count <= 20 && value.utf8.allSatisfy { (48...57).contains($0) }
    }

    static func recipients(_ selected: [String], eligible: [String]) -> [String]? {
        let selected = Set(selected), eligible = Set(eligible)
        guard !selected.isEmpty, selected.count <= limit, selected.isSubset(of: eligible),
              selected.allSatisfy(identifier) else { return nil }
        return selected.sorted()
    }

    static func matches(_ query: String, name: String, nickname: String = "") -> Bool {
        let query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return query.isEmpty || name.localizedStandardContains(query) || nickname.localizedStandardContains(query)
    }
}

struct CallInviteSelection {
    private(set) var chosen: Set<String> = []

    mutating func reconcile(eligible: [String]) { chosen.formIntersection(eligible) }
    mutating func clear() { chosen.removeAll() }

    mutating func toggle(_ id: String, eligible: [String]) {
        reconcile(eligible: eligible)
        if chosen.contains(id) { chosen.remove(id) }
        else if chosen.count < CallInvitePolicy.limit, eligible.contains(id), CallInvitePolicy.identifier(id) { chosen.insert(id) }
    }

    /// Never silently picks the first 50 of a larger group. Selection alone rings nobody.
    @discardableResult mutating func selectAll(eligible: [String]) -> Bool {
        guard let people = CallInvitePolicy.recipients(eligible, eligible: eligible) else { return false }
        chosen = Set(people)
        return true
    }
}
