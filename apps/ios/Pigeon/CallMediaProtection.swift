#if os(iOS)
import Combine
import SwiftUI

@MainActor final class CallMediaObserver: ObservableObject {
    private weak var calls: Calls?
    private var current: AnyCancellable?
    private var phase: AnyCancellable?
    private var callID: UUID?

    func attach(_ calls: Calls) {
        guard self.calls !== calls else { return }
        self.calls = calls
        current = calls.$current.sink { [weak self] call in self?.observe(call) }
    }

    private func observe(_ call: CallSession?) {
        phase = nil
        callID = call?.id
        guard let call else { CallMedia.shared.update(blocked: false); return }
        // @Published sends before its property changes. Use its payload, not calls.active.
        // Neither presented nor waiting owns audio; minimizing cannot release this reservation.
        phase = call.$phase.sink { [weak self, weak call] phase in
            guard let self, let call, self.callID == call.id else { return }
            CallMedia.shared.update(blocked: !phase.ended)
        }
    }
}

@MainActor private struct CallMediaProtection: ViewModifier {
    let calls: Calls
    @StateObject private var observer = CallMediaObserver()

    func body(content: Content) -> some View {
        content.onAppear { observer.attach(calls) }
    }
}

extension View {
    /// Install beside callPresentation on the app root, so pending voice starts are protected too.
    @MainActor func callMediaProtection(_ calls: Calls) -> some View {
        modifier(CallMediaProtection(calls: calls))
    }
}
#endif
