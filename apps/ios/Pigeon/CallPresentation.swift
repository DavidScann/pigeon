#if os(iOS)
import SwiftUI
import UIKit

/// A separate app window keeps the return banner reachable over sheets and media viewers.
/// It stays below Lock's alert window and passes all touches outside the compact banner through.
@MainActor private struct CallPresentation: UIViewRepresentable {
    let calls: Calls
    @EnvironmentObject private var model: Model
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var phase

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> Anchor { Anchor() }
    func updateUIView(_ view: Anchor, context: Context) {
        let coordinator = context.coordinator
        view.changed = { [weak view, weak coordinator] in
            guard let scene = view?.window?.windowScene else { return }
            coordinator?.attach(to: scene, calls: calls, model: model, scheme: scheme, phase: phase)
        }
        view.changed?()
    }
    static func dismantleUIView(_ view: Anchor, coordinator: Coordinator) { view.changed = nil; coordinator.close() }

    final class Anchor: UIView {
        var changed: (() -> Void)?
        override func didMoveToWindow() { super.didMoveToWindow(); changed?() }
    }

    @MainActor final class Coordinator {
        private var window: CallWindow?
        private weak var previousKey: UIWindow?

        func attach(to scene: UIWindowScene, calls: Calls, model: Model, scheme: ColorScheme, phase: ScenePhase) {
            if let window, window.windowScene !== scene { close() }
            if window == nil {
                let window = CallWindow(windowScene: scene)
                window.frame = scene.coordinateSpace.bounds
                window.windowLevel = .normal + 1
                window.backgroundColor = .clear
                window.isOpaque = false
                self.window = window
            }
            guard let window else { return }
            let root = CallWindowRoot(calls: calls) { [weak self] region in self?.area(region) }
                .environmentObject(model).environment(\.colorScheme, scheme).environment(\.scenePhase, phase)
            if let host = window.rootViewController as? UIHostingController<AnyView> { host.rootView = AnyView(root) }
            else {
                let host = UIHostingController(rootView: AnyView(root))
                host.view.backgroundColor = .clear
                window.rootViewController = host
            }
            window.isHidden = false
        }

        private func area(_ region: CallWindowRegion) {
            guard let window else { return }
            window.region = region
            window.rootViewController?.view.accessibilityViewIsModal = region.expanded
            if region.expanded, !window.isKeyWindow, UIApplication.shared.applicationState == .active {
                previousKey = window.windowScene?.windows.first { $0.isKeyWindow && $0 !== window }
                window.makeKey()
            } else if !region.expanded, window.isKeyWindow { previousKey?.makeKey() }
        }

        func close() {
            if window?.isKeyWindow == true { previousKey?.makeKey() }
            window?.isHidden = true; window?.rootViewController = nil; window = nil; previousKey = nil
        }
    }
}

@MainActor private final class CallWindow: UIWindow {
    var region = CallWindowRegion()
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        region.expanded || region.frame.contains(point)
    }
}

private struct CallWindowRegion: Equatable {
    var frame: CGRect = .zero
    var expanded = false
}

private struct CallWindowRegionKey: PreferenceKey {
    static let defaultValue = CallWindowRegion()
    static func reduce(value: inout CallWindowRegion, nextValue: () -> CallWindowRegion) { value = nextValue() }
}

@MainActor private struct CallWindowRoot: View {
    @EnvironmentObject private var model: Model
    @ObservedObject var calls: Calls
    let area: (CallWindowRegion) -> Void
    @State private var obscured = UIApplication.shared.applicationState != .active
    @State private var region = CallWindowRegion()

    var body: some View {
        ZStack(alignment: .top) {
            if let call = calls.current { CallWindowContent(call: call, calls: calls, obscured: obscured).id(call.id) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onPreferenceChange(CallWindowRegionKey.self) { region = $0; area($0) }
        .onChange(of: model.hidden) { if $0 { calls.backgrounded() } }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            obscured = true; calls.backgrounded()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
            obscured = false; calls.expireOffers(); area(region)
        }
    }
}

@MainActor private struct CallWindowContent: View {
    @EnvironmentObject private var model: Model
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls
    let obscured: Bool
    @State private var below = false

    var body: some View {
        Group {
            if calls.presented === call {
                CallPrivacyCover(call: call, calls: calls, obscured: obscured)
                    .background(region(expanded: true))
            } else if call.accepted, !call.phase.ended {
                Button { calls.restore(call) } label: {
                    HStack(spacing: 12) {
                        Image(systemName: model.hidden || obscured ? "lock.fill" : "phone.fill")
                        VStack(alignment: .leading, spacing: 3) {
                            Text(model.hidden || obscured ? "Call in progress" : call.title).font(.subheadline.bold()).lineLimit(1)
                            if model.hidden || obscured { Text("Unlock Pigeon to return").font(.caption) }
                            else {
                                HStack(spacing: 6) {
                                    Text("Return to call")
                                    if let at = call.connectedAt { Text(at, style: .timer).monospacedDigit() }
                                    else { Text(call.phase.words) }
                                }.font(.caption)
                                if calls.waiting != nil { Text("Another incoming call").font(.caption) }
                            }
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "arrow.up.left.and.arrow.down.right")
                    }
                    .foregroundStyle(.white).padding(12).frame(maxWidth: 360)
                    .background(Color(red: 0.1, green: 0.39, blue: 0.22), in: RoundedRectangle(cornerRadius: 14))
                    .contentShape(RoundedRectangle(cornerRadius: 14))
                }
                .buttonStyle(.plain).disabled(model.hidden || obscured)
                .accessibilityIdentifier("call-return-banner")
                .accessibilityHint("Return to this call. Swipe the banner up or down to move it.")
                .accessibilityAction(named: Text(below ? "Move banner up" : "Move banner down")) { below.toggle() }
                .simultaneousGesture(DragGesture(minimumDistance: 20).onEnded { drag in
                    guard abs(drag.translation.height) > 32 else { return }
                    below = drag.translation.height > 0
                })
                .background(region(expanded: false))
                // Reserve the navigation bar and bottom toolbar in the underlying window.
                .padding(.horizontal, 12).padding(.vertical, 60)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: below ? .bottom : .top)
                .privacySensitive()
            }
        }
    }

    private func region(expanded: Bool) -> some View {
        GeometryReader { geometry in
            Color.clear.preference(key: CallWindowRegionKey.self, value: CallWindowRegion(frame: geometry.frame(in: .global), expanded: expanded))
        }
    }
}

extension View {
    /// Install once on the root. The Model still owns call and media lifetimes.
    @MainActor func callPresentation(_ calls: Calls) -> some View {
        background { CallPresentation(calls: calls).frame(width: 0, height: 0).allowsHitTesting(false) }
    }
}
#endif
