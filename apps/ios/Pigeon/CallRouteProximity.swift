#if os(iOS)
import UIKit

/// UIKit blanks the display and suppresses touches near the receiver. A lease
/// restores any pre-existing monitoring and makes a late deinit harmless to
/// a newer call, including when the old CallSession remains on screen.
@MainActor final class CallRouteProximity {
    private let token = UUID()

    func update(_ on: Bool) {
        if on { CallRouteProximityLease.acquire(token) }
        else { CallRouteProximityLease.release(token) }
    }

    deinit {
        let token = token
        Task { @MainActor in CallRouteProximityLease.release(token) }
    }
}

@MainActor private enum CallRouteProximityLease {
    private static var owner: UUID?
    private static var previous = false

    static func acquire(_ token: UUID) {
        let device = UIDevice.current
        if owner == nil { previous = device.isProximityMonitoringEnabled }
        owner = token
        if !device.isProximityMonitoringEnabled { device.isProximityMonitoringEnabled = true }
    }

    static func release(_ token: UUID) {
        guard owner == token else { return }
        let device = UIDevice.current
        if device.isProximityMonitoringEnabled != previous { device.isProximityMonitoringEnabled = previous }
        owner = nil
    }
}
#endif
