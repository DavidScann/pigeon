import Foundation

/// Values that can be exercised without devices, accounts, sockets or media frameworks.
struct CallOrigin: Equatable {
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
        case 4: return .connecting
        case 5: return .talking
        case 6: return .reconnecting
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
