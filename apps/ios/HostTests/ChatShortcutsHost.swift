import Foundation

// Synthetic boundaries only. Both production shortcut files are compiled by the runner.
// No disk preferences, Apple SDK, account, bridge, transport, or device is involved.
@MainActor final class UserDefaults {
    static let standard = UserDefaults()
    static let didChangeNotification = Notification.Name("shortcut-defaults-changed")
    private var values: [String: Any] = [:]
    private(set) var writes = 0
    func object(forKey key: String) -> Any? { values[key] }
    func data(forKey key: String) -> Data? { values[key] as? Data }
    func set(_ value: Any?, forKey key: String) {
        values[key] = value
        writes += 1
        NotificationCenter.default.post(name: Self.didChangeNotification, object: self)
    }
    func removeObject(forKey key: String) {
        values.removeValue(forKey: key)
        writes += 1
        NotificationCenter.default.post(name: Self.didChangeNotification, object: self)
    }
}

final class UIApplicationShortcutIcon {
    enum Kind { case message }
    let type: Kind
    init(type: Kind) { self.type = type }
}
final class UIApplicationShortcutItem {
    let type: String
    let localizedTitle: String
    let localizedSubtitle: String?
    let icon: UIApplicationShortcutIcon?
    let userInfo: [String: NSSecureCoding]?
    init(type: String, localizedTitle: String, localizedSubtitle: String? = nil,
         icon: UIApplicationShortcutIcon? = nil, userInfo: [String: NSSecureCoding]? = nil) {
        self.type = type; self.localizedTitle = localizedTitle; self.localizedSubtitle = localizedSubtitle
        self.icon = icon; self.userInfo = userInfo
    }
}
@MainActor final class UIApplication {
    enum State { case active, inactive, background }
    enum LaunchOptionsKey: Hashable { case synthetic }
    static let shared = UIApplication()
    static let didBecomeActiveNotification = Notification.Name("shortcut-active")
    static let didEnterBackgroundNotification = Notification.Name("shortcut-background")
    static let protectedDataWillBecomeUnavailableNotification = Notification.Name("shortcut-protected")
    static let protectedDataDidBecomeAvailableNotification = Notification.Name("shortcut-unprotected")
    var applicationState = State.active
    var isProtectedDataAvailable = true
    var shortcutItems: [UIApplicationShortcutItem]? { didSet { publications += 1 } }
    private(set) var publications = 0
}
@MainActor protocol UIApplicationDelegate {}
@MainActor class UIScene: NSObject {
    struct ConnectionOptions { var shortcutItem: UIApplicationShortcutItem? }
}
@MainActor final class UIWindowScene: UIScene {}
@MainActor protocol UIWindowSceneDelegate {}
@MainActor final class UISceneConfiguration {
    let name: String?
    let role: UISceneSession.Role
    var delegateClass: AnyClass?
    init(name: String?, sessionRole: UISceneSession.Role) { self.name = name; role = sessionRole }
}
@MainActor final class UISceneSession {
    enum Role { case application }
    let role = Role.application
    let configuration = UISceneConfiguration(name: "Synthetic SwiftUI scene", sessionRole: .application)
}
@MainActor enum Choice {
    static let lock = "synthetic-app-lock"
    static func on(_ key: String) -> Bool { UserDefaults.standard.object(forKey: key) as? Bool == true }
}
struct Spot: Equatable { let id: String; let name: String }
struct Chat {
    let id: String
    let name: String
    let at: Date
    // Sentinels must never appear in UIKit or the routing table.
    let line = "SYNTHETIC PRIVATE MESSAGE CONTENT"
    let file = "/synthetic/private/file.jpg"
    var spot: Spot { Spot(id: id, name: name) }
}
@MainActor final class Model {
    static let shared = Model()
    var account: String?
    var accountGeneration = 0
    var opening = false
    var loaded = false
    var accountBusy = false
    var hidden = false
    var accountStorageUnavailable = false
    var expired = false
    var demo = false
    var chats: [Chat] = []
    var shown: [Spot] = []
    // Deliberately has no compose, send, Engine, URL, or network methods.
    func show(_ spot: Spot) { shown.append(spot) }
}
