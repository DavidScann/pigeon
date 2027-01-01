#if os(iOS)
import AVFoundation
import Combine
import SwiftUI
import UIKit

/// Subscribe to published values themselves: @Published sends before the stored value changes.
/// Feedback therefore stops on Answer/End/lock without waiting for a SwiftUI render.
@MainActor private final class CallFeedbackObserver: ObservableObject {
    private let controller = CallFeedbackController(output: CallFeedbackPlayer(), scheduler: CallFeedbackScheduler())
    private weak var calls: Calls?
    private weak var model: Model?
    private var subscriptions = Set<AnyCancellable>()
    private var callSubscription: AnyCancellable?
    private var state: CallFeedbackState?
    private var account: String?
    private var busy = true, expired = true, hidden = true
    private var foreground = false, unlocked = false
    private var active = false, protectedData = false
    private var interrupted = false, mediaAvailable = true

    func attach(calls: Calls, model: Model) {
        guard self.calls !== calls || self.model !== model else { refresh(); return }
        detach()
        self.calls = calls; self.model = model
        active = UIApplication.shared.applicationState == .active
        protectedData = UIApplication.shared.isProtectedDataAvailable
        model.$account.combineLatest(model.$accountBusy, model.$expired, model.$hidden)
            .sink { [weak self] account, busy, expired, hidden in
                guard let self else { return }
                self.account = account; self.busy = busy; self.expired = expired; self.hidden = hidden
                self.refresh()
            }.store(in: &subscriptions)
        calls.$current.sink { [weak self] call in self?.observe(call) }.store(in: &subscriptions)
        listen(UIApplication.willResignActiveNotification) { $0.active = false }
        listen(UIApplication.didEnterBackgroundNotification) { $0.active = false }
        listen(UIApplication.didBecomeActiveNotification) { $0.active = true }
        listen(UIApplication.protectedDataWillBecomeUnavailableNotification) { $0.protectedData = false }
        listen(UIApplication.protectedDataDidBecomeAvailableNotification) { $0.protectedData = true }
        listen(AVAudioSession.mediaServicesWereLostNotification) { $0.mediaAvailable = false }
        listen(AVAudioSession.mediaServicesWereResetNotification) { $0.mediaAvailable = true }
        NotificationCenter.default.publisher(for: AVAudioSession.interruptionNotification)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] note in
                guard let self, let raw = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue,
                      let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
                self.interrupted = type == .began
                self.refresh()
            }.store(in: &subscriptions)
    }

    func visibility(foreground: Bool, unlocked: Bool) {
        self.foreground = foreground; self.unlocked = unlocked
        refresh()
    }

    func detach() {
        subscriptions.removeAll(); callSubscription = nil
        controller.stop(); state = nil
        calls = nil; model = nil
        foreground = false; unlocked = false
        interrupted = false; mediaAvailable = true
    }

    private func observe(_ call: CallSession?) {
        callSubscription = nil
        state = nil
        guard let call else { refresh(); return }
        // No waiting/presented subscription: minimizing and waiting offers cannot ring again.
        callSubscription = call.$phase.combineLatest(call.$answering, call.audio.$routes)
            .sink { [weak self, weak call] phase, answering, routes in
                guard let self, let call else { return }
                self.state = CallFeedbackState(id: call.id, origin: call.origin, phase: phase, incoming: call.incoming,
                                               accepted: call.accepted, answering: answering, until: call.until,
                                               audioActive: routes.isActive && !routes.isInterrupted)
                self.refresh()
            }
    }

    private func refresh() {
        var origin: CallOrigin?
        if let model, let account, !busy, !expired, !model.demo, let session = model.session, !model.inbox.isEmpty {
            origin = CallOrigin(account: account, inbox: model.inbox, session: session)
        }
        controller.update(call: state, context: CallFeedbackContext(origin: origin, foreground: foreground && active,
                          unlocked: unlocked && !hidden && protectedData, audioAvailable: !interrupted && mediaAvailable))
    }

    private func listen(_ name: Notification.Name, change: @escaping @MainActor (CallFeedbackObserver) -> Void) {
        // Audio-session notifications may originate off the main thread. Never synchronously
        // wait for the main queue while CallAudio is changing its session.
        NotificationCenter.default.publisher(for: name).receive(on: DispatchQueue.main).sink { [weak self] _ in
            guard let self else { return }
            change(self); self.refresh()
        }.store(in: &subscriptions)
    }
}

@MainActor private struct CallFeedbackModifier: ViewModifier {
    let calls: Calls
    let model: Model
    let locked: Bool
    @Environment(\.scenePhase) private var scene
    @StateObject private var feedback = CallFeedbackObserver()

    func body(content: Content) -> some View {
        content
            .onAppear {
                feedback.attach(calls: calls, model: model)
                feedback.visibility(foreground: scene == .active, unlocked: !locked)
            }
            .onChange(of: scene) { feedback.visibility(foreground: $0 == .active, unlocked: !locked) }
            .onChange(of: locked) { feedback.visibility(foreground: scene == .active, unlocked: !$0) }
            .onDisappear { feedback.detach() }
    }
}

extension View {
    /// Install once beside .callPresentation on PigeonApp's root, passing both lock gates.
    @MainActor func callFeedback(_ calls: Calls, model: Model, locked: Bool) -> some View {
        modifier(CallFeedbackModifier(calls: calls, model: model, locked: locked))
    }
}
#endif
