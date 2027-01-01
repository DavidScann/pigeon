import LocalAuthentication
import SwiftUI

/// Hides the app until its owner is back. The cover is a window of its own, so that it also lies over
/// sheets and in the app switcher.
@MainActor final class Lock: ObservableObject {
    @Published private(set) var locked = Choice.on(Choice.lock) && Vault.read(.session) != nil
    private var window: UIWindow?
    /// When it left the screen. This clock cannot be set, and goes on while the device sleeps.
    private var left: ContinuousClock.Instant?, asking = false
    private var fresh = true

    static var possible: Bool { LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) }

    static func passed(_ why: String) async -> Bool {
        // Whoever removed the passcode had to know it.
        guard possible else { return true }
        return (try? await LAContext().evaluatePolicy(.deviceOwnerAuthentication, localizedReason: why)) ?? false
    }

    func moved(to scene: ScenePhase, signedIn: Bool) {
        guard Choice.on(Choice.lock), signedIn || locked else { uncover(); locked = false; return }
        switch scene {
        case .background:
            if left == nil { left = .now }
            cover()
        case .inactive: if !asking { cover() }
        case .active:
            if let left, left.duration(to: .now) >= .seconds(UserDefaults.standard.integer(forKey: Choice.lockAfter) * 60) { locked = true }
            let back = left != nil || fresh
            (left, fresh) = (nil, false)
            if locked { cover(); if back { unlock() } } else { uncover() }
        @unknown default: break
        }
    }

    func unlock() {
        guard !asking else { return }
        asking = true
        Task {
            if await Self.passed("Unlock Pigeon") { locked = false; uncover() }
            asking = false
        }
    }

    private func cover() {
        guard window == nil, let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
        scene.windows.forEach { $0.endEditing(true) }
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: Cover(lock: self))
        window.isHidden = false
        self.window = window
    }

    private func uncover() { window?.isHidden = true; window = nil }
}

struct Cover: View {
    @ObservedObject var lock: Lock

    var body: some View {
        ZStack {
            Color(.systemBackground).ignoresSafeArea()
            PigeonPrompt {
                ZStack { Image("Bird").resizable(); Image("Wing").resizable() }.frame(width: 76, height: 76).accessibilityHidden(true)
                if lock.locked {
                    Text("Pigeon is locked.")
                    Button("Unlock") { lock.unlock() }.buttonStyle(.borderedProminent).controlSize(.large).buttonBorderShape(.capsule).tint(Color.pigeon)
                }
            }
        }
    }
}
