import Foundation

@MainActor @main struct CallFeedbackTests {
    @MainActor static func main() {
        policy(); cadence(); transitions(); failures(); waves()
        print("CallFeedback: \(checks) policy, cadence, cancellation and PCM checks passed")
    }

    @MainActor private static var checks = 0
    @MainActor private static func check(_ value: @autoclosure () -> Bool, _ message: String) {
        checks += 1; precondition(value(), message)
    }
    private static let origin = CallOrigin(account: "synthetic", inbox: "/synthetic/inbox", session: 3)
    private static let time = Date(timeIntervalSince1970: 1_000)
    private static var context: CallFeedbackContext { CallFeedbackContext(origin: origin, foreground: true, unlocked: true) }
    private static func incoming(until: Date = time.addingTimeInterval(8)) -> CallFeedbackState {
        CallFeedbackState(id: UUID(), origin: origin, phase: .incoming, incoming: true, accepted: false,
                          answering: false, until: until, audioActive: false)
    }
    private static func outgoing() -> CallFeedbackState {
        CallFeedbackState(id: UUID(), origin: origin, phase: .ringing, incoming: false, accepted: true,
                          answering: false, until: nil, audioActive: true)
    }
    @MainActor private static func policy() {
        let phases: [CallPhase] = [.incoming, .preparing, .ringing, .connecting, .talking, .reconnecting, .ended("Synthetic end")]
        for phase in phases {
            for isIncoming in [true, false] {
                for accepted in [true, false] {
                    for answering in [true, false] {
                        for audio in [true, false] {
                            var call = isIncoming ? incoming() : outgoing()
                            call.phase = phase; call.accepted = accepted; call.answering = answering; call.audioActive = audio
                            let result = CallFeedbackPolicy.request(for: call, context: context, now: time)
                            let expected: CallFeedbackKind? = isIncoming
                                ? (phase == .incoming && !accepted && !answering ? .incoming : nil)
                                : (phase == .ringing && accepted && audio ? .ringback : nil)
                            check(result?.kind == expected, "phase/answer/audio matrix")
                        }
                    }
                }
            }
        }
        for call in [incoming(), outgoing()] {
            var blocked = context; blocked.foreground = false
            check(CallFeedbackPolicy.request(for: call, context: blocked, now: time) == nil, "inactive/background suppressed")
            blocked = context; blocked.unlocked = false
            check(CallFeedbackPolicy.request(for: call, context: blocked, now: time) == nil, "lock suppressed")
            blocked = context; blocked.audioAvailable = false
            check(CallFeedbackPolicy.request(for: call, context: blocked, now: time) == nil, "interruption/media loss suppressed")
            for wrong in [nil, CallOrigin(account: "other", inbox: origin.inbox, session: origin.session),
                          CallOrigin(account: origin.account, inbox: "other", session: origin.session),
                          CallOrigin(account: origin.account, inbox: origin.inbox, session: origin.session + 1)] {
                blocked = context; blocked.origin = wrong
                check(CallFeedbackPolicy.request(for: call, context: blocked, now: time) == nil, "exact account/inbox/session required")
            }
        }
        for expiry: Date? in [nil, time, time.addingTimeInterval(-1)] {
            var call = incoming(); call.until = expiry
            check(CallFeedbackPolicy.request(for: call, context: context, now: time) == nil, "absent/expired offer silent")
        }
        check(CallFeedbackPolicy.request(for: nil, context: context, now: time) == nil, "no call silent")
    }

    @MainActor private static func cadence() {
        let fixture = FeedbackFixture(time: time)
        let call = incoming()
        fixture.controller.update(call: call, context: context)
        check(fixture.output.events == ["start:incoming", "pulse"], "one immediate incoming pulse")
        for _ in 0..<20 { fixture.controller.update(call: call, context: context) }
        check(fixture.output.events.count == 2 && fixture.scheduler.pending.count == 1, "duplicate status never restarts cadence")
        fixture.scheduler.advance(to: time.addingTimeInterval(2.79))
        check(fixture.output.pulses == 1, "no early pulse")
        fixture.scheduler.advance(to: time.addingTimeInterval(2.8))
        check(fixture.output.pulses == 2, "cadence pulse")
        fixture.scheduler.advance(to: time.addingTimeInterval(8))
        check(fixture.output.pulses == 3 && fixture.output.events.last == "stop", "expiry independently stops between pulses")
        check(fixture.controller.request == nil && fixture.scheduler.pending.isEmpty, "expiry clears work")
        fixture.scheduler.advance(to: time.addingTimeInterval(60))
        check(fixture.output.pulses == 3, "expired timer never resurrects ring")
        let short = FeedbackFixture(time: time)
        short.controller.update(call: incoming(until: time.addingTimeInterval(0.05)), context: context)
        short.scheduler.advance(to: time.addingTimeInterval(0.05))
        check(short.output.pulses == 1 && short.output.events.last == "stop", "very short offers expire promptly")
    }

    @MainActor private static func transitions() {
        for reason in ["answer", "accepted", "ended", "background", "lock", "account", "nil", "interruption"] {
            let fixture = FeedbackFixture(time: time)
            var call: CallFeedbackState? = incoming()
            var allowed = context
            fixture.controller.update(call: call, context: allowed)
            let stale = fixture.scheduler.pending.first!
            switch reason {
            case "answer": call?.answering = true
            case "accepted": call?.accepted = true
            case "ended": call?.phase = .ended("done")
            case "background": allowed.foreground = false
            case "lock": allowed.unlocked = false
            case "account": allowed.origin = nil
            case "nil": call = nil
            default: allowed.audioAvailable = false
            }
            fixture.controller.update(call: call, context: allowed)
            check(fixture.output.events.last == "stop" && !fixture.controller.playing, "immediate stop on \(reason)")
            stale.fire() // A callback already enqueued when cancellation won the race.
            check(fixture.output.pulses == 1 && fixture.scheduler.pending.isEmpty, "late pulse ignored after \(reason)")
        }
        let fixture = FeedbackFixture(time: time)
        let first = incoming()
        fixture.controller.update(call: first, context: context)
        let stale = fixture.scheduler.pending.first!
        fixture.controller.update(call: incoming(), context: context)
        check(fixture.output.events == ["start:incoming", "pulse", "stop", "start:incoming", "pulse"], "replacement call has a new owner")
        stale.fire()
        check(fixture.output.pulses == 2, "old owner callback cannot pulse replacement")
        var outgoing = outgoing()
        fixture.controller.update(call: outgoing, context: context)
        check(fixture.output.events.suffix(2) == ["stop", "start:ringback"] && fixture.scheduler.pending.isEmpty, "ringback has no incoming timer")
        for _ in 0..<10 { fixture.controller.update(call: outgoing, context: context) }
        check(fixture.output.events.filter { $0 == "start:ringback" }.count == 1, "ringback survives unrelated publications")
        outgoing.phase = .talking
        fixture.controller.update(call: outgoing, context: context)
        check(fixture.output.events.last == "stop", "remote answer stops ringback immediately")
        fixture.controller.stop(); fixture.controller.stop()
        check(fixture.output.events.filter { $0 == "stop" }.count == 3, "stop idempotent")
    }

    @MainActor private static func failures() {
        let fixture = FeedbackFixture(time: time)
        fixture.output.succeeds = false
        let call = outgoing()
        fixture.controller.update(call: call, context: context)
        for _ in 0..<10 { fixture.controller.update(call: call, context: context) }
        check(fixture.output.events == ["start:ringback", "stop"] && !fixture.controller.playing, "failed player is cleaned up without a retry storm")
        fixture.controller.stop()
        fixture.output.succeeds = true
        fixture.controller.update(call: call, context: context)
        check(fixture.controller.playing, "new foreground attempt may recover")
    }

    @MainActor private static func waves() {
        for (data, seconds) in [(CallFeedbackTone.incoming, 0.36), (CallFeedbackTone.ringback, 6.0)] {
            let bytes = Array(data)
            func u16(_ offset: Int) -> Int { Int(bytes[offset]) | Int(bytes[offset + 1]) << 8 }
            func u32(_ offset: Int) -> Int { u16(offset) | u16(offset + 2) << 16 }
            check(String(bytes: bytes[0..<4], encoding: .ascii) == "RIFF" && String(bytes: bytes[8..<16], encoding: .ascii) == "WAVEfmt ", "valid PCM WAV chunks")
            check(u32(4) + 8 == bytes.count && u32(40) + 44 == bytes.count, "chunk lengths match payload")
            check(u16(20) == 1 && u16(22) == 1 && u16(34) == 16, "uncompressed mono signed 16-bit PCM")
            check(u32(24) == CallFeedbackTone.rate && u32(28) == CallFeedbackTone.rate * 2, "rate and byte rate agree")
            check(bytes.count == 44 + Int(seconds * Double(CallFeedbackTone.rate)) * 2, "bounded duration")
            let samples = stride(from: 44, to: bytes.count, by: 2).map { Int(Int16(bitPattern: UInt16(u16($0)))) }
            check(samples.first == 0 && samples.last == 0 && samples.contains { $0 != 0 }, "no edge click and nonempty signaling audio")
            check(samples.allSatisfy { abs($0) < 12_000 }, "tone amplitude stays bounded below clipping")
        }
        let ringback = Array(CallFeedbackTone.ringback.dropFirst(44))
        check(ringback.dropFirst(2 * CallFeedbackTone.rate * 2).allSatisfy { $0 == 0 }, "ringback has four seconds of actual silence")
        let incoming = Array(CallFeedbackTone.incoming.dropFirst(44))
        let gap = incoming[(Int(0.12 * Double(CallFeedbackTone.rate)) * 2)..<(Int(0.21 * Double(CallFeedbackTone.rate)) * 2)]
        check(gap.allSatisfy { $0 == 0 }, "incoming two-pulse alert has a silent gap")
    }
}

@MainActor private final class FeedbackOutput: CallFeedbackOutput {
    var succeeds = true
    var events: [String] = []
    var pulses: Int { events.filter { $0 == "pulse" }.count }
    func start(_ kind: CallFeedbackKind) -> Bool { events.append(kind == .incoming ? "start:incoming" : "start:ringback"); return succeeds }
    func pulseIncoming() { events.append("pulse") }
    func stop() { events.append("stop") }
}

@MainActor private final class FeedbackClock {
    var date: Date
    init(_ date: Date) { self.date = date }
}

@MainActor private final class FeedbackTimer: CallFeedbackCancellation {
    let deadline: Date
    let fire: @MainActor () -> Void
    var cancelled = false
    init(deadline: Date, fire: @escaping @MainActor () -> Void) { self.deadline = deadline; self.fire = fire }
    func cancel() { cancelled = true }
}

@MainActor private final class FeedbackScheduler: CallFeedbackScheduling {
    let clock: FeedbackClock
    var timers: [FeedbackTimer] = []
    var pending: [FeedbackTimer] { timers.filter { !$0.cancelled } }
    init(_ clock: FeedbackClock) { self.clock = clock }
    func after(_ delay: TimeInterval, perform: @escaping @MainActor () -> Void) -> any CallFeedbackCancellation {
        let timer = FeedbackTimer(deadline: clock.date.addingTimeInterval(delay), fire: perform)
        timers.append(timer); return timer
    }
    func advance(to date: Date) {
        while let next = pending.filter({ $0.deadline <= date }).min(by: { $0.deadline < $1.deadline }) {
            next.cancelled = true; clock.date = next.deadline; next.fire()
        }
        clock.date = date
    }
}

@MainActor private final class FeedbackFixture {
    let output = FeedbackOutput()
    let scheduler: FeedbackScheduler
    let controller: CallFeedbackController
    init(time: Date) {
        let scheduler = FeedbackScheduler(FeedbackClock(time))
        // Share one deterministic clock between the timer and policy.
        self.scheduler = scheduler
        controller = CallFeedbackController(output: output, scheduler: scheduler, now: { scheduler.clock.date })
    }
}
