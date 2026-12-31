import Foundation

/// Home Screen metadata only. Never give this type a message, attachment, URL or avatar.
struct ChatShortcutChat: Equatable {
    let id: String
    let name: String
    let at: Date
}

struct ChatShortcutItem: Equatable {
    let type: String
    let title: String
}

struct ChatShortcutContext {
    var account: String?
    var generation = 0
    var opening = false
    var loaded = false
    var busy = false
    var hidden = false
    var lockEnabled = false
    var protectedData = true
    var storageUnavailable = false
    var expired = false
    var demo = false
    var active = false

    var privateState: Bool {
        busy || hidden || lockEnabled || !protectedData || storageUnavailable || expired || demo
    }
}

/// A small local routing table survives termination, so a cold open can validate an opaque token.
/// Only account/thread IDs and random UUIDs are saved in the app's preferences; titles are never
/// persisted here. The system receives titles and UUIDs, never account/thread IDs or this table.
@MainActor final class ChatShortcutCatalog {
    static let prefix = "moe.saltcute.pigeon.chat."
    static let storageKey = "chat_shortcuts.catalog.v1"
    static let limit = 4

    private struct Entry: Codable { let thread: String; let token: String }
    private struct Registry: Codable {
        let version: Int
        let account: String
        let scope: String
        let entries: [Entry]
    }
    private struct Pending {
        let type: String
        let account: String
        let thread: String
        let generation: Int?
    }

    private let defaults: UserDefaults
    private var owner: String?
    private var generation: Int?
    private var pending: Pending?
    private(set) var items: [ChatShortcutItem] = []

    init(defaults: UserDefaults) { self.defaults = defaults }

    nonisolated static func preferenceKey(for account: String) -> String {
        "chat_shortcuts.enabled." + account
    }

    func enabled(for account: String?) -> Bool {
        guard let account, !account.isEmpty else { return false }
        return defaults.object(forKey: Self.preferenceKey(for: account)) as? Bool == true
    }

    /// Invalidating the table also rejects a stale item retained by the launcher or another scene.
    func clear() {
        pending = nil
        items = []
        if defaults.object(forKey: Self.storageKey) != nil { defaults.removeObject(forKey: Self.storageKey) }
    }

    func setEnabled(_ enabled: Bool, for account: String) {
        clear()
        defaults.set(enabled, forKey: Self.preferenceKey(for: account))
    }

    func forget(_ account: String) {
        clear()
        defaults.removeObject(forKey: Self.preferenceKey(for: account))
    }

    /// Queue only a currently issued item. A cold action may wait for the initial account restore;
    /// a warm action must already belong to the live account and generation. Nothing waits for unlock.
    @discardableResult
    func receive(_ type: String, cold: Bool, hasPayload: Bool = false, context: ChatShortcutContext) -> Bool {
        pending = nil
        guard !context.privateState else { clear(); return false }
        guard !hasPayload else { return false }
        if let owner, owner != context.account || generation != context.generation { clear(); return false }
        guard let registry = registry(), enabled(for: registry.account),
              let entry = registry.entries.first(where: { type == Self.type(registry.scope, $0.token) }) else { return false }
        if cold && context.opening {
            guard context.account == nil || context.account == registry.account else { return false }
        } else {
            guard context.account == registry.account, !context.opening else { return false }
        }
        pending = Pending(type: type, account: registry.account, thread: entry.thread,
                          generation: cold && context.opening ? nil : context.generation)
        return true
    }

    /// Returns a validated saved chat to navigate to, at most once, when the scene is active.
    /// All transitions are synchronous on MainActor: no old asynchronous refresh can republish names.
    func refresh(_ context: ChatShortcutContext, chats: [ChatShortcutChat]) -> String? {
        guard !context.privateState else { clear(); return nil }
        if context.opening {
            // Preserve only the cold-start routing table until the selected account is known.
            // A later restore or account transition cannot preserve an earlier live catalog.
            if owner != nil { clear() } else { items = [] }
            return nil
        }
        guard let account = context.account, !account.isEmpty, enabled(for: account) else { clear(); return nil }
        if let owner, owner != account || generation != context.generation { clear() }
        owner = account
        generation = context.generation
        guard context.loaded else { items = []; return nil }

        var seen = Set<String>()
        let recent = chats.enumerated().filter { !$0.element.id.isEmpty && $0.element.id.utf8.count <= 512 }
            .sorted { a, b in a.element.at == b.element.at ? a.offset < b.offset : a.element.at > b.element.at }
            .map(\.element).filter { seen.insert($0.id).inserted }.prefix(Self.limit)
        let previous = registry().flatMap { $0.account == account ? $0 : nil }
        let scope = previous?.scope ?? UUID().uuidString
        let entries = recent.map { chat in
            Entry(thread: chat.id, token: previous?.entries.first(where: { $0.thread == chat.id })?.token ?? UUID().uuidString)
        }
        let next = Registry(version: 1, account: account, scope: scope, entries: entries)

        var destination: String?
        if let pending {
            let current = pending.account == account && (pending.generation == nil || pending.generation == context.generation)
                && entries.contains(where: { $0.thread == pending.thread && Self.type(scope, $0.token) == pending.type })
            if !current || context.active {
                self.pending = nil
                if current && context.active { destination = pending.thread }
            }
        }

        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        guard let data = try? encoder.encode(next) else { clear(); return nil }
        if defaults.data(forKey: Self.storageKey) != data { defaults.set(data, forKey: Self.storageKey) }
        items = zip(recent, entries).map { chat, entry in
            ChatShortcutItem(type: Self.type(scope, entry.token), title: Self.title(chat.name))
        }
        return destination
    }

    private func registry() -> Registry? {
        guard let data = defaults.data(forKey: Self.storageKey), data.count <= 16_384,
              let registry = try? JSONDecoder().decode(Registry.self, from: data),
              registry.version == 1, !registry.account.isEmpty, UUID(uuidString: registry.scope) != nil,
              registry.entries.count <= Self.limit,
              registry.entries.allSatisfy({ !$0.thread.isEmpty && $0.thread.utf8.count <= 512 && UUID(uuidString: $0.token) != nil }),
              Set(registry.entries.map(\.thread)).count == registry.entries.count,
              Set(registry.entries.map(\.token)).count == registry.entries.count else { return nil }
        return registry
    }

    private static func type(_ scope: String, _ token: String) -> String { prefix + scope + "." + token }

    private static func title(_ name: String) -> String {
        let safe = String(name.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) })
            .split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return safe.isEmpty ? "Chat" : String(safe.prefix(80))
    }
}
