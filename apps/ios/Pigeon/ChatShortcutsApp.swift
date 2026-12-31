import UIKit

/// The only UIKit boundary. Quick actions navigate to saved main-inbox chats; they never compose,
/// query the bridge, hand off URLs, or call any sending operation.
@MainActor enum ChatShortcuts {
    private static let catalog = ChatShortcutCatalog(defaults: .standard)
    private static var observers: [NSObjectProtocol] = []
    private static var protected = false
    private struct Choices: Equatable { let account: String?; let enabled: Bool; let lock: Bool }
    private static var choices: Choices?

    static func enabled(for account: String?) -> Bool { catalog.enabled(for: account) }

    static func setEnabled(_ enabled: Bool, for model: Model) {
        guard let account = model.account, !model.accountBusy, !model.opening, !model.hidden,
              !model.demo, !model.expired, !model.accountStorageUnavailable,
              !enabled || (!Choice.on(Choice.lock) && UIApplication.shared.isProtectedDataAvailable && !protected) else { return }
        UIApplication.shared.shortcutItems = []
        catalog.setEnabled(enabled, for: account)
        refresh(model)
    }

    static func forget(_ account: String) {
        UIApplication.shared.shortcutItems = []
        catalog.forget(account)
    }

    /// Called before the first await of account changes and again at account invalidation.
    static func accountChanged() {
        UIApplication.shared.shortcutItems = []
        catalog.clear()
    }

    static func ready() {
        guard observers.isEmpty else { return }
        // iOS persisted the previous process's items. Revalidate before publishing them again.
        UIApplication.shared.shortcutItems = []
        for name in [UserDefaults.didChangeNotification, UIApplication.didBecomeActiveNotification,
                     UIApplication.didEnterBackgroundNotification, UIApplication.protectedDataWillBecomeUnavailableNotification,
                     UIApplication.protectedDataDidBecomeAvailableNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated {
                    // Catalog writes also post this notification. Ignore them (and unrelated
                    // preferences) before touching either the catalog or UIKit again.
                    if name == UserDefaults.didChangeNotification {
                        let model = Model.shared
                        guard selected(model) != choices else { return }
                    }
                    if name == UIApplication.protectedDataWillBecomeUnavailableNotification { protected = true }
                    if name == UIApplication.protectedDataDidBecomeAvailableNotification { protected = false }
                    privacyChanged()
                }
            })
        }
    }

    static func privacyChanged() { refresh(Model.shared) }

    static func refresh(_ model: Model) {
        choices = selected(model)
        let context = context(model)
        // Do not even extract titles when privacy or account state prohibits publication.
        let chats = context.privateState || context.opening || !context.loaded || !catalog.enabled(for: context.account) ? [] : model.chats.map {
            ChatShortcutChat(id: $0.id, name: $0.name, at: $0.at)
        }
        let thread = catalog.refresh(context, chats: chats)
        let items = catalog.items.map {
            UIApplicationShortcutItem(type: $0.type, localizedTitle: $0.title, localizedSubtitle: nil,
                                      icon: UIApplicationShortcutIcon(type: .message), userInfo: nil)
        }
        let old = UIApplication.shared.shortcutItems ?? []
        if old.count != items.count || zip(old, items).contains(where: { $0.type != $1.type || $0.localizedTitle != $1.localizedTitle }) {
            UIApplication.shared.shortcutItems = items
        }
        guard let thread, let chat = model.chats.first(where: { $0.id == thread }) else { return }
        model.show(chat.spot)
    }

    @discardableResult
    static func receive(_ item: UIApplicationShortcutItem, cold: Bool = false) -> Bool {
        let model = Model.shared
        let accepted = catalog.receive(item.type, cold: cold, hasPayload: item.userInfo?.isEmpty == false, context: context(model))
        refresh(model)
        return accepted
    }

    private static func context(_ model: Model) -> ChatShortcutContext {
        ChatShortcutContext(account: model.account, generation: model.accountGeneration, opening: model.opening,
            loaded: model.loaded, busy: model.accountBusy, hidden: model.hidden, lockEnabled: Choice.on(Choice.lock),
            protectedData: UIApplication.shared.isProtectedDataAvailable && !protected,
            storageUnavailable: model.accountStorageUnavailable, expired: model.expired, demo: model.demo,
            active: UIApplication.shared.applicationState == .active)
    }

    private static func selected(_ model: Model) -> Choices {
        Choices(account: model.account, enabled: catalog.enabled(for: model.account), lock: Choice.on(Choice.lock))
    }
}

/// Standard SwiftUI delegate adaptation; no custom window, scene manifest, or entitlement is needed.
@MainActor final class ChatShortcutsAppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        ChatShortcuts.ready()
        return true
    }

    func application(_ application: UIApplication, configurationForConnecting session: UISceneSession,
                     options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let configuration = UISceneConfiguration(name: session.configuration.name, sessionRole: session.role)
        configuration.delegateClass = ChatShortcutsSceneDelegate.self
        return configuration
    }
}

@MainActor final class ChatShortcutsSceneDelegate: NSObject, UIWindowSceneDelegate {
    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        if let item = options.shortcutItem { ChatShortcuts.receive(item, cold: true) }
    }

    func windowScene(_ windowScene: UIWindowScene, performActionFor shortcutItem: UIApplicationShortcutItem,
                     completionHandler: @escaping (Bool) -> Void) {
        completionHandler(ChatShortcuts.receive(shortcutItem))
    }

    func sceneDidBecomeActive(_ scene: UIScene) { ChatShortcuts.refresh(Model.shared) }
}
