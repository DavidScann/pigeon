import Foundation

@main enum ChatShortcutsTests {
    struct Failure: Error { let message: String }
    @MainActor private static var checks = 0

    @MainActor static func main() throws {
        try choicesAndMetadata()
        try coldAndWarmRouting()
        try privacyAndAccountBoundaries()
        try staleAndMalformedItems()
        try applicationBoundary()
        print("Chat shortcut host checks passed (\(checks) assertions)")
    }

    @MainActor private static func check(_ passed: @autoclosure () -> Bool, _ message: String) throws {
        checks += 1
        if !passed() { throw Failure(message: message) }
    }

    private static let owner = "synthetic-owner-alice"
    private static let other = "synthetic-owner-bob"
    private static let chats: [ChatShortcutChat] = (0..<6).map {
        ChatShortcutChat(id: "private-thread-\($0)", name: "Person \($0)", at: Date(timeIntervalSince1970: Double($0)))
    }

    private static func live(_ account: String = owner, generation: Int = 1, active: Bool = true) -> ChatShortcutContext {
        ChatShortcutContext(account: account, generation: generation, loaded: true, active: active)
    }

    @MainActor private static func issued(_ catalog: ChatShortcutCatalog, account: String = owner) -> ChatShortcutItem {
        catalog.setEnabled(true, for: account)
        _ = catalog.refresh(live(account), chats: chats)
        return catalog.items[0]
    }

    @MainActor private static func choicesAndMetadata() throws {
        let defaults = UserDefaults(), catalog = ChatShortcutCatalog(defaults: defaults)
        try check(!catalog.enabled(for: owner) && !catalog.enabled(for: nil), "Default is explicit opt-out")
        defaults.set("true", forKey: ChatShortcutCatalog.preferenceKey(for: owner))
        try check(!catalog.enabled(for: owner), "Malformed preference cannot opt in")
        _ = catalog.refresh(live(), chats: chats)
        try check(catalog.items.isEmpty, "Disabled publishes nothing")
        let first = issued(catalog)
        try check(!catalog.enabled(for: other), "Opt-in is per account")
        try check(catalog.items.map(\.title) == ["Person 5", "Person 4", "Person 3", "Person 2"], "Four newest saved chats")
        try check(catalog.items.allSatisfy { !$0.type.contains(owner) && !$0.type.contains("private-thread") }, "System identifiers contain no account/thread IDs")
        for item in catalog.items {
            let parts = item.type.dropFirst(ChatShortcutCatalog.prefix.count).split(separator: ".")
            try check(parts.count == 2 && parts.allSatisfy { UUID(uuidString: String($0)) != nil }, "Opaque scope and token")
        }
        let stored = defaults.data(forKey: ChatShortcutCatalog.storageKey)!
        let text = String(decoding: stored, as: UTF8.self)
        try check(!text.contains("Person") && !text.contains("PRIVATE MESSAGE"), "Local table never stores titles or contents")
        let writes = defaults.writes
        _ = catalog.refresh(live(), chats: chats)
        try check(defaults.writes == writes && catalog.items[0] == first, "Unchanged refresh never writes preferences or rotates tokens")
        catalog.clear()
        let afterClear = defaults.writes
        for _ in 0..<20 { catalog.clear() }
        try check(defaults.writes == afterClear, "Repeated clearing never posts defaults notifications")
        _ = catalog.refresh(live(), chats: [
            .init(id: "a", name: "  \n\t", at: .distantFuture),
            .init(id: "a", name: "duplicate", at: .distantPast),
            .init(id: "b", name: String(repeating: "x", count: 200), at: .distantPast),
            .init(id: "", name: "invalid", at: .distantFuture)
        ])
        try check(catalog.items.map(\.title) == ["Chat", String(repeating: "x", count: 80)], "Blank, duplicate, empty ID and oversized title handling")
    }

    @MainActor private static func coldAndWarmRouting() throws {
        let defaults = UserDefaults(), old = ChatShortcutCatalog(defaults: defaults)
        let item = issued(old)
        let cold = ChatShortcutCatalog(defaults: defaults)
        let opening = ChatShortcutContext(account: nil, opening: true)
        try check(cold.receive(item.type, cold: true, context: opening), "Cold callback accepts only previously issued token")
        try check(cold.refresh(opening, chats: []) == nil && cold.items.isEmpty, "No names while account restore is pending")
        var loading = live(active: false); loading.loaded = false
        try check(cold.refresh(loading, chats: []) == nil, "Wait for saved inbox")
        try check(cold.refresh(live(active: false), chats: chats) == nil, "Inactive scene does not navigate")
        try check(cold.refresh(live(), chats: chats) == "private-thread-5", "Cold action revalidates restored account and saved chat")
        try check(cold.refresh(live(), chats: chats) == nil, "Cold action is consumed once")
        try check(cold.receive(item.type, cold: false, context: live(active: false)), "Warm callback queues while scene activates")
        try check(cold.refresh(live(), chats: chats) == "private-thread-5", "Warm action validates and opens same saved chat")
        let noAccount = ChatShortcutContext(account: nil, opening: true)
        try check(!ChatShortcutCatalog(defaults: defaults).receive(item.type, cold: false, context: noAccount), "Warm open never waits for another account")
        let changed = ChatShortcutCatalog(defaults: defaults)
        try check(changed.receive(item.type, cold: true, context: opening), "Synthetic mismatched restore queued")
        changed.setEnabled(true, for: other)
        try check(changed.refresh(live(other), chats: chats) == nil, "Cold action cannot switch to or navigate another account")
    }

    @MainActor private static func privacyAndAccountBoundaries() throws {
        let privateStates: [(String, (inout ChatShortcutContext) -> Void)] = [
            ("app lock enabled while unlocked", { $0.lockEnabled = true }),
            ("locked account", { $0.hidden = true }),
            ("device data locked", { $0.protectedData = false }),
            ("account change in progress", { $0.busy = true }),
            ("account storage unavailable", { $0.storageUnavailable = true }),
            ("expired session", { $0.expired = true }),
            ("demo", { $0.demo = true }),
            ("logout", { $0.account = nil })
        ]
        for (name, change) in privateStates {
            let defaults = UserDefaults(), catalog = ChatShortcutCatalog(defaults: defaults)
            let item = issued(catalog)
            try check(catalog.receive(item.type, cold: false, context: live(active: false)), "Queue before \(name)")
            var blocked = live(); change(&blocked)
            try check(catalog.refresh(blocked, chats: chats) == nil && catalog.items.isEmpty, "Immediately clears on \(name)")
            try check(defaults.object(forKey: ChatShortcutCatalog.storageKey) == nil, "Revokes routing table on \(name)")
            _ = catalog.refresh(live(), chats: chats)
            try check(!catalog.receive(item.type, cold: false, context: live()), "Old token stays invalid after \(name) ends")
            try check(catalog.refresh(live(), chats: chats) == nil, "No deferred navigation after \(name)")
            // Privacy is also checked in the receive path, before any refresh has run.
            let next = catalog.items[0]
            if blocked.account != nil {
                try check(!catalog.receive(next.type, cold: false, context: blocked), "Receive independently guards \(name)")
            }
        }
        let defaults = UserDefaults(), catalog = ChatShortcutCatalog(defaults: defaults)
        let alice = issued(catalog)
        catalog.setEnabled(true, for: other)
        _ = catalog.refresh(live(other, generation: 2), chats: chats)
        try check(!catalog.receive(alice.type, cold: false, context: live(other, generation: 2)), "Same thread ID in another account cannot cross-route")
        _ = catalog.refresh(live(generation: 3), chats: chats)
        try check(!catalog.receive(alice.type, cold: false, context: live(generation: 3)), "Round-trip A→B→A never revives token")
        let sameAccount = catalog.items[0]
        try check(!catalog.receive(sameAccount.type, cold: false, context: live(generation: 4)), "Generation change is checked before warm acceptance")
        _ = catalog.refresh(live(generation: 4), chats: chats)
        let optedOut = catalog.items[0]
        catalog.setEnabled(false, for: owner)
        try check(catalog.items.isEmpty && !catalog.enabled(for: owner), "Opt-out clears immediately")
        _ = catalog.refresh(live(generation: 4), chats: chats)
        try check(!catalog.receive(optedOut.type, cold: false, context: live(generation: 4)), "Opt-out rejects cached actions")
        catalog.setEnabled(true, for: owner)
        catalog.forget(owner)
        try check(!catalog.enabled(for: owner) && catalog.items.isEmpty, "Removal forgets opt-in for re-login")
        try check(catalog.enabled(for: other), "Removal preserves another account's explicit choice")
    }

    @MainActor private static func staleAndMalformedItems() throws {
        let defaults = UserDefaults(), catalog = ChatShortcutCatalog(defaults: defaults)
        let item = issued(catalog)
        for type in ["", "new-message", owner, item.type + ".extra", item.type.lowercased(),
                     ChatShortcutCatalog.prefix + UUID().uuidString + "." + UUID().uuidString] {
            try check(!catalog.receive(type, cold: false, context: live()), "Reject unknown or noncanonical action")
        }
        try check(catalog.receive(item.type, cold: false, context: live()), "Queue before chat removal")
        try check(catalog.refresh(live(), chats: Array(chats.dropLast())) == nil, "Removed or no-longer-recent chat does not open")
        let fresh = catalog.items[0]
        defaults.set(Data("not a registry".utf8), forKey: ChatShortcutCatalog.storageKey)
        try check(!catalog.receive(fresh.type, cold: true, context: live()), "Corrupted routing table rejects tokens")
        _ = catalog.refresh(live(), chats: chats)
        try check(!catalog.receive(fresh.type, cold: false, context: live()), "Recovery creates a new opaque scope")
        _ = catalog.refresh(live(), chats: [])
        try check(catalog.items.isEmpty, "Empty inbox removes all dynamic items")
    }

    @MainActor private static func applicationBoundary() throws {
        let model = Model.shared, app = UIApplication.shared
        model.account = owner; model.loaded = true; model.accountGeneration = 20
        model.chats = chats.map { Chat(id: $0.id, name: $0.name, at: $0.at) }
        let delegate = ChatShortcutsAppDelegate()
        try check(delegate.application(app, didFinishLaunchingWithOptions: nil), "SwiftUI application delegate launches")
        ChatShortcuts.setEnabled(true, for: model)
        try check(app.shortcutItems?.count == 4, "UIKit receives dynamic items")
        try check(app.shortcutItems?.allSatisfy { $0.userInfo == nil && $0.localizedSubtitle == nil && $0.icon?.type == .message } == true, "No IDs, contents, file data or image in UIKit payload")
        let item = app.shortcutItems![0]
        let session = UISceneSession(), scene = UIWindowScene()
        let config = delegate.application(app, configurationForConnecting: session, options: .init(shortcutItem: nil))
        try check(config.delegateClass.map(ObjectIdentifier.init) == ObjectIdentifier(ChatShortcutsSceneDelegate.self)
                  && config.name == session.configuration.name, "Normal scene configuration adds only quick-action delegate")
        let sceneDelegate = ChatShortcutsSceneDelegate()
        var completions: [Bool] = []
        app.applicationState = .inactive
        sceneDelegate.windowScene(scene, performActionFor: item) { completions.append($0) }
        try check(completions == [true] && model.shown.isEmpty, "Warm delegate completes once and waits for active scene")
        app.applicationState = .active
        sceneDelegate.sceneDidBecomeActive(scene)
        try check(model.shown == [.init(id: "private-thread-5", name: "Person 5")], "Warm delegate navigates only saved destination")
        let navigations = model.shown.count
        let forged = UIApplicationShortcutItem(type: item.type, localizedTitle: "ignored", userInfo: ["send": "secret" as NSString])
        try check(!ChatShortcuts.receive(forged) && model.shown.count == navigations, "Extra action payload cannot compose or navigate")
        app.applicationState = .inactive
        sceneDelegate.windowScene(scene, performActionFor: item) { completions.append($0) }
        try check(!ChatShortcuts.receive(forged), "Malformed callback supersedes pending valid action")
        app.applicationState = .active
        sceneDelegate.sceneDidBecomeActive(scene)
        try check(model.shown.count == navigations, "Malformed callback cannot replay an earlier pending action")
        let beforeWrites = UserDefaults.standard.writes, beforePublish = app.publications
        for _ in 0..<50 {
            NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: nil)
            ChatShortcuts.refresh(model)
        }
        try check(UserDefaults.standard.writes == beforeWrites && app.publications == beforePublish, "Defaults observer and refresh cannot recursively write/republish")
        // Synchronous preference notifications model the worst-case reentrancy of a setting change.
        UserDefaults.standard.set(true, forKey: Choice.lock)
        try check(app.shortcutItems?.isEmpty == true, "App lock preference immediately removes system names")
        try check(!ChatShortcuts.receive(item) && model.shown.count == navigations, "App-lock-enabled warm callback never opens")
        ChatShortcuts.setEnabled(true, for: model)
        try check(app.shortcutItems?.isEmpty == true, "Cannot enable visible shortcuts with app lock")
        UserDefaults.standard.set(false, forKey: Choice.lock)
        ChatShortcuts.refresh(model)
        try check(!ChatShortcuts.receive(item), "Unlock cannot revive earlier item")
        let protectedItem = app.shortcutItems![0]
        NotificationCenter.default.post(name: UIApplication.protectedDataWillBecomeUnavailableNotification, object: nil)
        try check(app.shortcutItems?.isEmpty == true, "Will-lock notification clears even before UIKit flag changes")
        NotificationCenter.default.post(name: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil)
        try check(!ChatShortcuts.receive(protectedItem), "Device unlock does not replay item")
        let coldItem = app.shortcutItems![0]
        model.opening = true; model.loaded = false; app.applicationState = .inactive
        sceneDelegate.scene(scene, willConnectTo: session, options: .init(shortcutItem: coldItem))
        // A second process's pure catalog is exercised above; this callback must still fail closed.
        try check(model.shown.count == navigations, "Cold scene hook never navigates while opening")
        ChatShortcuts.accountChanged()
        model.accountGeneration += 1; model.opening = false; model.loaded = true; app.applicationState = .active
        ChatShortcuts.refresh(model)
        try check(model.shown.count == navigations && !ChatShortcuts.receive(coldItem), "Account invalidation cancels cold callback")
        ChatShortcuts.setEnabled(false, for: model)
        try check(app.shortcutItems?.isEmpty == true, "Settings opt-out clears UIKit synchronously")
        model.demo = true
        ChatShortcuts.setEnabled(true, for: model)
        try check(!ChatShortcuts.enabled(for: owner), "Demo cannot opt in")
        model.demo = false
        ChatShortcuts.forget(owner)
        try check(!ChatShortcuts.enabled(for: owner), "Model logout hook forgets preference")
    }
}
