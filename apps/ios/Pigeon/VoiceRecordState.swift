import Foundation

/// The recording rules, also driven by the host regressions without an audio device. Every permission answer
/// belongs to one attempt, so leaving, cancelling or starting again makes older answers harmless.
struct VoiceRecordState: Equatable {
    enum Mode { case held, handsFree }
    enum Phase { case idle, permission, ready, recording, review }
    enum Release { case none, discard, send }

    static let minimum = 1.0
    static let maximum = 300.0
    static let sampleLimit = 3_001

    private(set) var phase = Phase.idle
    private(set) var mode = Mode.handsFree
    private(set) var ticket: UInt64 = 0
    private(set) var seconds = 0.0

    var showing: Bool { phase != .idle }
    var recording: Bool { phase == .recording }
    var holding: Bool { mode == .held && (phase == .permission || phase == .ready || phase == .recording) }

    mutating func begin(_ mode: Mode) -> UInt64? {
        guard phase == .idle else { return nil }
        ticket &+= 1
        self.mode = mode
        seconds = 0
        phase = .permission
        return ticket
    }

    /// A permission prompt takes away the held finger. Only the tap path can continue after a prompt.
    @discardableResult mutating func permitted(_ granted: Bool, ticket: UInt64, prompted: Bool) -> Bool {
        guard self.ticket == ticket, phase == .permission else { return false }
        guard granted, !(prompted && mode == .held) else { clear(); return false }
        phase = .ready
        return true
    }

    @discardableResult mutating func started(ticket: UInt64) -> Bool {
        guard self.ticket == ticket, phase == .ready else { return false }
        phase = .recording
        return true
    }

    /// Recording time only moves forward, and never beyond the upload limit.
    @discardableResult mutating func heard(_ elapsed: Double, ticket: UInt64) -> Bool {
        guard self.ticket == ticket, recording else { return false }
        seconds = max(seconds, Self.duration(elapsed))
        return seconds == Self.maximum
    }

    @discardableResult mutating func lock() -> Bool {
        guard phase == .recording, mode == .held else { return false }
        mode = .handsFree
        return true
    }

    func release(cancelled: Bool) -> Release {
        guard holding else { return .none }
        return cancelled || phase != .recording ? .discard : .send
    }

    /// Every automatic stop goes to review. A later finger release can never send it.
    @discardableResult mutating func stopped(_ elapsed: Double, ticket: UInt64, valid: Bool, minimum: Double = 0) -> Bool {
        guard self.ticket == ticket, recording else { return false }
        // Finalized file duration is authoritative, including a failed or truncated recording.
        seconds = Self.duration(elapsed)
        guard valid, seconds > 0, seconds >= minimum else { clear(); return false }
        phase = .review
        return true
    }

    /// Taking a reviewed file transfers ownership once to the outbox.
    @discardableResult mutating func take() -> Bool {
        guard phase == .review else { return false }
        clear()
        return true
    }

    mutating func clear() {
        phase = .idle
        seconds = 0
    }

    static func duration(_ value: Double) -> Double {
        guard value.isFinite else { return 0 }
        return min(max(0, value), maximum)
    }

    /// The loudest of each of 64 stretches, against the loudest of all.
    static func bars(_ levels: [Int]) -> [Int] {
        guard !levels.isEmpty else { return [] }
        let levels = levels.map { min(100, max(0, $0)) }
        let most = max(1, levels.max()!), count = min(64, levels.count)
        return (0..<count).map { at in
            let from = at * levels.count / count, to = max(from + 1, (at + 1) * levels.count / count)
            return levels[from..<to].max()! * 100 / most
        }
    }
}

/// One microphone touch. Distances and the one-second minimum match Android's HoldToRecord.
struct VoiceRecordTouch {
    enum Phase { case idle, pressed, held, spent }
    enum Action { case none, tap, release, discard, lock }
    static let delay = 0.5
    static let cancelDistance = 96.0
    static let lockDistance = 72.0

    private(set) var phase = Phase.idle
    private(set) var sideways = 0.0
    private(set) var upwards = 0.0
    var leaving: Bool { phase == .held && sideways > 1 }

    mutating func down() { phase = .pressed; sideways = 0; upwards = 0 }

    @discardableResult mutating func held() -> Bool {
        guard phase == .pressed else { return false }
        phase = .held
        return true
    }

    /// Positive x is towards the start of the row; the UIKit control mirrors right-to-left touches.
    mutating func move(towardsStart x: Double, up y: Double) -> Action {
        if phase == .pressed {
            if hypot(x, y) > Self.cancelDistance { phase = .spent }
            return .none
        }
        guard phase == .held else { return .none }
        sideways = max(0, x) / Self.cancelDistance
        upwards = max(0, y) / Self.lockDistance
        guard upwards >= 1, y >= x else { return .none }
        phase = .spent
        return .lock
    }

    mutating func up() -> Action {
        let action: Action = phase == .pressed ? .tap : phase == .held ? (leaving ? .discard : .release) : .none
        phase = .idle
        return action
    }

    mutating func cancel() -> Action {
        let action: Action = phase == .held ? .discard : .none
        phase = .idle
        return action
    }

    /// A duration limit, interruption or failed start spent this touch already.
    mutating func ended() { if phase == .held { phase = .spent } }
}
