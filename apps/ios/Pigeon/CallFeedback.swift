import Foundation

enum CallFeedbackKind: Equatable { case incoming, ringback }

/// Only the current call is represented here. A waiting offer never owns feedback.
struct CallFeedbackState: Equatable {
    let id: UUID
    let origin: CallOrigin
    var phase: CallPhase
    var incoming: Bool
    var accepted: Bool
    var answering: Bool
    var until: Date?
    var audioActive: Bool
}

struct CallFeedbackContext: Equatable {
    var origin: CallOrigin?
    var foreground: Bool
    var unlocked: Bool
    var audioAvailable = true
}

struct CallFeedbackRequest: Equatable {
    let id: UUID
    let origin: CallOrigin
    let kind: CallFeedbackKind
}

enum CallFeedbackPolicy {
    static func request(for call: CallFeedbackState?, context: CallFeedbackContext, now: Date) -> CallFeedbackRequest? {
        guard let call, context.foreground, context.unlocked, context.audioAvailable,
              context.origin == call.origin else { return nil }
        if call.incoming {
            guard call.phase == .incoming, !call.accepted, !call.answering,
                  let until = call.until, until > now else { return nil }
            return CallFeedbackRequest(id: call.id, origin: call.origin, kind: .incoming)
        }
        // Wait for CallAudio to own a usable voice session. Feedback never activates one.
        guard call.phase == .ringing, call.accepted, call.audioActive else { return nil }
        return CallFeedbackRequest(id: call.id, origin: call.origin, kind: .ringback)
    }
}

@MainActor protocol CallFeedbackOutput: AnyObject {
    func start(_ kind: CallFeedbackKind) -> Bool
    func pulseIncoming()
    func stop()
}

@MainActor protocol CallFeedbackCancellation: AnyObject { func cancel() }

@MainActor protocol CallFeedbackScheduling {
    func after(_ delay: TimeInterval, perform: @escaping @MainActor () -> Void) -> any CallFeedbackCancellation
}

/// A single owner, with a cancellable incoming cadence and an independent expiry check.
/// Duplicate publications never restart either sound. Every delayed pulse checks its generation.
@MainActor final class CallFeedbackController {
    static let incomingInterval: TimeInterval = 2.8
    private let output: any CallFeedbackOutput
    private let scheduler: any CallFeedbackScheduling
    private let now: () -> Date
    private var call: CallFeedbackState?
    private var context = CallFeedbackContext(origin: nil, foreground: false, unlocked: false)
    private var timer: (any CallFeedbackCancellation)?
    private var generation: UInt64 = 0
    private(set) var request: CallFeedbackRequest?
    private(set) var playing = false

    init(output: any CallFeedbackOutput, scheduler: any CallFeedbackScheduling, now: @escaping () -> Date = Date.init) {
        self.output = output; self.scheduler = scheduler; self.now = now
    }

    func update(call: CallFeedbackState?, context: CallFeedbackContext) {
        self.call = call; self.context = context
        reconcile()
    }

    func stop() {
        call = nil
        reconcile()
    }

    private func reconcile() {
        let next = CallFeedbackPolicy.request(for: call, context: context, now: now())
        guard next != request else { return }
        generation &+= 1
        timer?.cancel(); timer = nil
        if request != nil { output.stop() }
        request = next; playing = false
        guard let next else { return }
        // A failed player is not retried on every unrelated UI/model publication.
        guard output.start(next.kind) else { output.stop(); return }
        playing = true
        if next.kind == .incoming { output.pulseIncoming(); scheduleIncoming() }
    }

    private func scheduleIncoming() {
        guard let until = call?.until, let request, request.kind == .incoming, playing else { return }
        let delay = min(Self.incomingInterval, until.timeIntervalSince(now()))
        guard delay > 0 else { reconcile(); return }
        let ticket = generation
        timer = scheduler.after(delay) { [weak self] in
            guard let self, self.generation == ticket, self.request == request, self.playing else { return }
            self.timer = nil
            self.reconcile()
            guard self.generation == ticket, self.request == request, self.playing else { return }
            self.output.pulseIncoming()
            self.scheduleIncoming()
        }
    }
}

@MainActor struct CallFeedbackScheduler: CallFeedbackScheduling {
    func after(_ delay: TimeInterval, perform: @escaping @MainActor () -> Void) -> any CallFeedbackCancellation {
        let task = Task { @MainActor in
            do { try await Task.sleep(nanoseconds: UInt64(max(0, delay) * 1_000_000_000)) } catch { return }
            guard !Task.isCancelled else { return }
            perform()
        }
        return CallFeedbackScheduledTask(task)
    }
}

@MainActor private final class CallFeedbackScheduledTask: CallFeedbackCancellation {
    private let task: Task<Void, Never>
    init(_ task: Task<Void, Never>) { self.task = task }
    func cancel() { task.cancel() }
    deinit { task.cancel() }
}
