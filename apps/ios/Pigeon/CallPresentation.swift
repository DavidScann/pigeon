#if os(iOS)
import SwiftUI
import UIKit

/// Keep the call above sheets and below the app lock. Only the expanded screen takes focus.
@MainActor private struct CallPresentation: UIViewRepresentable {
    @ObservedObject var calls: Calls
    @ObservedObject var call: CallSession
    let obscured: Bool
    let bannerHeight: CGFloat
    @Binding var below: Bool
    @EnvironmentObject private var model: Model
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var phase

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> Anchor { Anchor() }
    func updateUIView(_ view: Anchor, context: Context) {
        let coordinator = context.coordinator
        view.changed = { [weak view, weak coordinator] in
            guard let source = view?.window, let coordinator else { return }
            coordinator.display(self, above: source)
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
        private weak var source: UIWindow?

        func display(_ presentation: CallPresentation, above source: UIWindow) {
            let call = presentation.call, calls = presentation.calls
            let expanded = calls.presented === call
            guard let scene = source.windowScene, calls.current === call,
                  expanded || (call.accepted && !call.phase.ended) else { close(); return }
            if self.source !== source || window?.windowScene !== scene { close() }
            self.source = source
            let window = window ?? CallWindow(windowScene: scene)
            if self.window == nil {
                window.frame = scene.coordinateSpace.bounds
                window.windowLevel = .normal + 1
                window.backgroundColor = .clear
                window.isOpaque = false
                self.window = window
            }
            let privateScreen = presentation.model.hidden || presentation.obscured || presentation.phase != .active
            if expanded {
                let root = AnyView(CallPrivacyCover(call: call, calls: calls, obscured: privateScreen)
                    .environmentObject(presentation.model).environment(\.colorScheme, presentation.scheme)
                    .environment(\.scenePhase, presentation.phase))
                if let host = window.rootViewController as? UIHostingController<AnyView> { host.rootView = root }
                else { window.rootViewController = UIHostingController(rootView: root) }
                window.rootViewController?.view.accessibilityViewIsModal = true
                window.isHidden = false
                if !window.isKeyWindow, UIApplication.shared.applicationState == .active { window.makeKey() }
            } else {
                if window.isKeyWindow { source.makeKey() }
                let banner = window.rootViewController as? CallBanner ?? CallBanner()
                if window.rootViewController !== banner { window.rootViewController = banner }
                banner.update(call, calls: calls, hidden: privateScreen, height: presentation.bannerHeight,
                              below: presentation.$below)
                window.isHidden = false
            }
        }

        func close() {
            if window?.isKeyWindow == true { source?.makeKey() }
            window?.isHidden = true
            window?.rootViewController = nil
            window = nil
            source = nil
        }
    }
}

@MainActor private final class CallWindow: UIWindow {
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        guard let banner = rootViewController as? CallBanner else { return super.point(inside: point, with: event) }
        return banner.button.bounds.contains(banner.button.convert(point, from: self))
    }
}

/// A single native button keeps its accessibility identity across changes of key window.
/// UIKit hit testing uses this same button's bounds, independent of SwiftUI layout passes.
@MainActor private final class CallBanner: UIViewController {
    let button = UIButton(type: .system)
    private weak var call: CallSession?
    private weak var calls: Calls?
    private var below: Binding<Bool> = .constant(false)
    private var height: NSLayoutConstraint?
    private var placedBelow: Bool?
    private var position: NSLayoutConstraint?
    private var clock: Timer?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        view.accessibilityViewIsModal = false
        button.translatesAutoresizingMaskIntoConstraints = false
        button.accessibilityIdentifier = "call-return-banner"
        button.isAccessibilityElement = true
        button.addTarget(self, action: #selector(restore), for: .touchUpInside)
        view.addSubview(button)
        let safe = view.safeAreaLayoutGuide
        let width = button.widthAnchor.constraint(equalToConstant: 360)
        width.priority = .defaultHigh
        NSLayoutConstraint.activate([
            button.centerXAnchor.constraint(equalTo: safe.centerXAnchor),
            button.widthAnchor.constraint(lessThanOrEqualTo: safe.widthAnchor, constant: -24),
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 48), width
        ])
        for direction in [UISwipeGestureRecognizer.Direction.up, .down] {
            let gesture = UISwipeGestureRecognizer(target: self, action: #selector(swipe(_:)))
            gesture.direction = direction
            button.addGestureRecognizer(gesture)
        }
        height = button.heightAnchor.constraint(equalToConstant: 50)
        height?.isActive = true
    }

    func update(_ call: CallSession, calls: Calls, hidden: Bool, height: CGFloat, below: Binding<Bool>) {
        loadViewIfNeeded()
        self.call = call
        self.calls = calls
        self.height?.constant = height
        self.below = below
        move()
        button.isEnabled = !hidden
        paint()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        clock?.invalidate()
        clock = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] timer in
            guard let self else { timer.invalidate(); return }
            Task { @MainActor in self.paint() }
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        clock?.invalidate()
        clock = nil
    }

    private func paint() {
        guard let call else { return }
        let hidden = !button.isEnabled || UIApplication.shared.applicationState != .active
        var configuration = UIButton.Configuration.filled()
        configuration.baseBackgroundColor = UIColor(red: 0.1, green: 0.39, blue: 0.22, alpha: 1)
        configuration.baseForegroundColor = .white
        configuration.cornerStyle = .large
        configuration.image = UIImage(systemName: hidden ? "lock.fill" : "phone.fill")
        configuration.imagePadding = 10
        configuration.title = hidden ? "Call in progress" : "Return to call"
        configuration.titleLineBreakMode = .byTruncatingTail
        configuration.subtitleLineBreakMode = .byTruncatingTail
        if hidden { configuration.subtitle = "Unlock Pigeon to return" }
        else if calls?.waiting != nil { configuration.subtitle = "Another incoming call" }
        else {
            let time = call.connectedAt.map { date -> String in
                let seconds = max(0, Int(-date.timeIntervalSinceNow))
                return String(format: "%d:%02d", seconds / 60, seconds % 60)
            }
            configuration.subtitle = call.title + " · " + (time ?? call.phase.words)
        }
        button.configuration = configuration
        button.accessibilityLabel = configuration.title
        button.accessibilityValue = configuration.subtitle
    }

    @objc private func restore() {
        guard let call, button.isEnabled, UIApplication.shared.applicationState == .active else { return }
        calls?.restore(call)
    }
    @objc private func swipe(_ gesture: UISwipeGestureRecognizer) { below.wrappedValue = gesture.direction == .down }
    @objc private func changeEdge(_ action: UIAccessibilityCustomAction) -> Bool { below.wrappedValue.toggle(); return true }

    private func move() {
        guard placedBelow != below.wrappedValue else { return }
        placedBelow = below.wrappedValue
        position?.isActive = false
        let safe = view.safeAreaLayoutGuide
        position = below.wrappedValue ? button.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -4)
                                      : button.topAnchor.constraint(equalTo: safe.topAnchor, constant: 4)
        position?.isActive = true
        button.accessibilityCustomActions = [UIAccessibilityCustomAction(name: below.wrappedValue ? "Move banner up" : "Move banner down",
                                                                         target: self, selector: #selector(changeEdge(_:)))]
    }
}

@MainActor private struct CallDisplay: ViewModifier {
    @ObservedObject var calls: Calls
    @ObservedObject private var audio = CallMedia.shared
    @EnvironmentObject private var model: Model
    @State private var obscured = UIApplication.shared.applicationState != .active
    @State private var below = false
    @ScaledMetric(relativeTo: .body) private var scaledHeight: CGFloat = 50

    init(calls: Calls) { self.calls = calls }

    func body(content: Content) -> some View {
        let height = min(100, max(48, scaledHeight))
        let compact = calls.presented == nil && calls.current?.accepted == true && audio.blocked
        // The secondary window still reaches above sheets. Reserve its exact strip in
        // the main window so the banner cannot cover navigation, search or the composer.
        content
            .padding(.top, compact && !below ? height + 8 : 0)
            .padding(.bottom, compact && below ? height + 8 : 0)
            .background {
                if let call = calls.current {
                    CallPresentation(calls: calls, call: call, obscured: obscured, bannerHeight: height, below: $below)
                        .id(call.id).frame(width: 0, height: 0).allowsHitTesting(false)
                }
            }
            .onChange(of: calls.current?.id) { _ in below = false }
            .onChange(of: model.hidden) { if $0 { calls.backgrounded() } }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
                obscured = true; calls.backgrounded()
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
                obscured = false; calls.expireOffers()
            }
    }
}

extension View {
    @MainActor func callPresentation(_ calls: Calls) -> some View {
        modifier(CallDisplay(calls: calls))
    }
}
#endif
