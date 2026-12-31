import Foundation

/// Serializes account changes independently of SwiftUI. The injected transport is the existing Rust
/// account/start/stop/sign_out API; host tests use an entirely synthetic transport and store.
@MainActor final class AccountLifecycle {
    enum Failure: Error, LocalizedError {
        case busy, locked, pending, identity, start, stop
        var errorDescription: String? {
            switch self {
            case .busy: return "An account is still opening or closing. Try again when it finishes."
            case .locked: return "Unlock Pigeon before changing accounts."
            case .pending: return "Finish or cancel sends and uploads, and wait for other changes before changing accounts. Unsent drafts stay with their account."
            case .identity: return "This login belongs to a different account. Use Add account to keep it separately."
            case .start: return "Couldn’t open this account. Your saved accounts and chats are still on this device."
            case .stop: return "Couldn’t close the connection. No other account was connected. Try again."
            }
        }
    }

    struct Hooks {
        let identify: @MainActor (String) async throws -> String
        let start: @MainActor (AccountStore.Entry) async throws -> Int
        let stop: @MainActor (Int, Bool) async throws -> Void
        let prepare: @MainActor (String) throws -> Void
        let authorize: @MainActor () async -> Bool
        let accessible: @MainActor () -> Bool
        let pending: @MainActor () -> Bool
        let invalidate: @MainActor () -> Void
        let close: @MainActor () -> Void
        let open: @MainActor (AccountStore.Entry) -> Void
        let changed: @MainActor () -> Void
    }

    let store: AccountStore
    let hooks: Hooks
    private(set) var active: String?
    private(set) var session: Int?
    private(set) var busy = false
    private(set) var connecting = false
    // A start whose selection could not be saved must be stopped before any further start.
    private var unfinished: Int?

    init(store: AccountStore, hooks: Hooks) { self.store = store; self.hooks = hooks }

    func restore() throws {
        guard let entry = try store.selected else { return }
        try hooks.prepare(entry.id)
        active = entry.id
        hooks.open(entry)
    }

    func signIn(_ cookies: String, expected: String? = nil) async throws {
        try await begin()
        defer { finish() }
        let id = try await hooks.identify(cookies)
        guard expected == nil || id == expected else { throw Failure.identity }
        try check()
        try hooks.prepare(id)
        _ = try store.add(id, cookies: cookies)
        try await move(to: store.entry(id))
    }

    func select(_ id: String) async throws {
        try await begin()
        defer { finish() }
        let entry = try store.entry(id)
        guard try await hooks.identify(entry.cookies) == id else { throw Failure.identity }
        try check()
        try hooks.prepare(id)
        if active != id || session == nil { try await move(to: entry) }
    }

    func remove(_ id: String) async throws {
        try await begin()
        defer { finish() }
        let entry = try store.entry(id)
        try await drain()
        if active != id { try store.remove(id); return }
        try await stop(signOut: true)
        hooks.close()
        do { try store.remove(id) } catch { await recover(entry); throw error }
        active = nil
        hooks.changed()
    }

    /// A reconnect shares the same gate as account changes. Repeated network callbacks start once.
    func connect() async throws {
        guard !busy, !connecting, session == nil, let active else { return }
        connecting = true
        defer { connecting = false; hooks.changed() }
        try await drain()
        let entry = try store.entry(active)
        guard try await hooks.identify(entry.cookies) == active else { throw Failure.identity }
        session = try await hooks.start(entry)
        hooks.changed()
    }

    func disconnect() async throws {
        guard !busy, !connecting else { return }
        connecting = true
        defer { connecting = false; hooks.changed() }
        try await stop(signOut: false, invalidate: false)
    }

    private func begin() async throws {
        guard !busy, !connecting else { throw Failure.busy }
        try check()
        busy = true
        hooks.changed()
        do {
            guard await hooks.authorize(), !Task.isCancelled else { throw Failure.locked }
            try check()
        } catch { finish(); throw error }
    }

    private func check() throws {
        guard !Task.isCancelled, hooks.accessible() else { throw Failure.locked }
        guard !hooks.pending() else { throw Failure.pending }
    }

    private func finish() { busy = false; hooks.changed() }

    private func drain() async throws {
        if let unfinished {
            do { try await hooks.stop(unfinished, false); self.unfinished = nil } catch { throw Failure.stop }
        }
    }

    private func stop(signOut: Bool, invalidate: Bool = true) async throws {
        try await drain()
        if invalidate { hooks.invalidate() }
        if let session {
            do { try await hooks.stop(session, signOut) } catch { throw Failure.stop }
            self.session = nil
        }
    }

    private func move(to entry: AccountStore.Entry) async throws {
        let previous = try active.map { try store.entry($0) }
        try await stop(signOut: false)
        hooks.close()
        active = nil
        do {
            try check()
            let started = try await hooks.start(entry)
            do { try check(); try store.select(entry.id) } catch {
                do { try await hooks.stop(started, false) } catch { unfinished = started }
                throw error
            }
            session = started
            active = entry.id
            hooks.open(entry)
            hooks.changed()
        } catch {
            if let previous { await recover(previous) }
            if unfinished != nil { throw Failure.stop }
            throw error
        }
    }

    private func recover(_ entry: AccountStore.Entry) async {
        active = entry.id
        if unfinished == nil { session = try? await hooks.start(entry) }
        hooks.open(entry)
        hooks.changed()
    }
}
