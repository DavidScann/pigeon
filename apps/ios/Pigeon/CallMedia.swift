import Foundation
#if os(iOS)
import Combine
#endif

/// Media owns no call lifetime. A call reserves audio even while minimized or preparing.
@MainActor final class CallMedia {
    static let shared = CallMedia()
    static let blockedNotification = Notification.Name("PigeonCallMediaBlocked")
    #if os(iOS)
    @Published private(set) var blocked = false
    #else
    private(set) var blocked = false
    #endif
    private(set) var generation: UInt64 = 0

    /// A download or permission answer from before a call cannot start audio after it ends.
    func permits(_ ticket: UInt64) -> Bool { !blocked && ticket == generation }

    func update(blocked: Bool) {
        guard self.blocked != blocked else { return }
        self.blocked = blocked
        generation &+= 1
        if blocked {
            // Called on MainActor, synchronously before Calls can configure its audio session.
            NotificationCenter.default.post(name: Self.blockedNotification, object: self)
        }
    }
}

#if os(iOS)
extension CallMedia: ObservableObject {}
#endif
