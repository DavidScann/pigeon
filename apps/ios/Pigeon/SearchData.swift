import Foundation
#if canImport(Combine)
import Combine
#endif

/// A search belongs to one incarnation of an account, even after switching away and back.
struct SearchKey: Hashable {
    let account, inbox, thread, query: String
    let generation: Int
    let session: Int?
    let tab: Int?
    let encrypted: Bool

    static func words(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// The same scalar count and control-character limits as the native server search.
    var canSearchServer: Bool {
        let scalars = query.unicodeScalars
        return !encrypted && (2...128).contains(scalars.count)
            && !scalars.contains { $0.value < 32 || (127...159).contains($0.value) }
    }

    func question(_ operation: String, _ fields: [String: Any]) -> [String: Any] {
        ["op": "chat", "account": account, "inbox": inbox, "session": session ?? 0,
         "thread": thread, "ask": [operation: fields]]
    }

    /// Resolving a recent destination never needs a live session or searches another account.
    func savedChatInfo(_ thread: String) -> [String: Any] {
        ["op": "chat", "account": account, "inbox": inbox, "session": 0,
         "thread": thread, "ask": ["info": [String: Any]()]]
    }
}

/// All I/O is injected so the actual paging and cancellation paths run in offline host tests.
@MainActor struct SearchBridge {
    var current: () -> Bool
    var online: () -> Bool
    var ask: (String, [String: Any], String) async throws -> [String: Any]
    /// Cleanup uses the captured account/session, never whichever account is now selected.
    var close: (String, Int, String) async -> Void
    var debounce: () async throws -> Void = { try await Task.sleep(nanoseconds: 180_000_000) }
    var pause: () async throws -> Void = { try await Task.sleep(nanoseconds: 250_000_000) }
}

private enum SearchFailure: Error { case answer, unavailable }

/// The same ten destinations as Android's RecentSearches, stored as IDs only in this account's Keep.
enum SearchChatHistory {
    static let limit = 10

    static func valid(_ id: String) -> Bool {
        !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && id.utf8.count <= 512
            && !id.unicodeScalars.contains { CharacterSet.controlCharacters.contains($0) }
    }

    static func ids(_ saved: [String]?) -> [String] {
        var seen = Set<String>(), result: [String] = []
        for id in saved ?? [] where valid(id) && seen.insert(id).inserted {
            result.append(id)
            if result.count == limit { break }
        }
        return result
    }

    static func adding(_ id: String, to saved: [String]?) -> [String] {
        valid(id) ? ids([id] + (saved ?? [])) : ids(saved)
    }

    static func removing(_ id: String, from saved: [String]?) -> [String] { ids(saved).filter { $0 != id } }
}

/// A name from the current local chat info, never from query history, stored labels or a server hit.
struct SearchRecentChat: Identifiable, Equatable {
    let id, name: String
    let encrypted, group: Bool

    init?(_ id: String, info: [String: Any]) {
        guard SearchChatHistory.valid(id), let encrypted = info["encrypted"] as? Bool, let kind = info["kind"] as? Int,
              encrypted ? [15, 16].contains(kind) : [1, 2].contains(kind),
              info["blocked"] as? Bool == false, info["restricted"] as? Bool == false,
              let folder = info["folder"] as? String, ["inbox", "archived"].contains(folder),
              let listed = info["listed"] as? Bool, let member = info["member"] as? Bool,
              member || !listed && [1, 15].contains(kind) else { return nil }
        let peer = info["peer"] as? String ?? ""
        let other = (info["members"] as? [[String: Any]])?.first { !peer.isEmpty && $0["id"] as? String == peer }
        let name = [other?["nickname"], other?["name"], info["name"]].compactMap { $0 as? String }
            .map { $0.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
            .first { !$0.isEmpty && !$0.unicodeScalars.contains { CharacterSet.controlCharacters.contains($0) } }
        guard let name else { return nil }
        self.id = id
        self.name = name
        self.encrypted = encrypted
        group = kind == 2 || kind == 16
    }
}

/// Only a bounded set of saved IDs is read. Revision and owner checks hide old names synchronously.
@MainActor final class SearchRecents: ObservableObject {
    struct Request: Hashable {
        let key: SearchKey
        let ids: [String]
        let revision: Int

        init(key: SearchKey, chats: [String]?, revision: Int) {
            self.key = key
            ids = SearchChatHistory.ids(chats)
            self.revision = revision
        }
    }

    @Published private(set) var rows: [SearchRecentChat] = []
    @Published private(set) var busy = false
    private var request: Request?
    private var bridge: SearchBridge?
    private var ticket = UUID()
    private var work: Task<Void, Never>?

    func shows(_ request: Request?) -> Bool { request != nil && request == self.request && bridge?.current() == true }
    func shown(_ request: Request?) -> [SearchRecentChat] { shows(request) ? rows : [] }

    func clear() {
        work?.cancel()
        ticket = UUID()
        request = nil
        bridge = nil
        rows = []
        busy = false
    }

    @discardableResult func start(_ request: Request, _ bridge: SearchBridge) -> Task<Void, Never>? {
        clear()
        guard bridge.current(), request.key.query.isEmpty, request.key.thread.isEmpty, request.key.tab == nil else { return nil }
        self.request = request
        self.bridge = bridge
        let mine = ticket
        busy = !request.ids.isEmpty
        work = Task {
            let wanted = { mine == self.ticket && !Task.isCancelled && bridge.current() }
            var found: [SearchRecentChat] = []
            for id in request.ids {
                guard wanted() else { return }
                let info = try? await bridge.ask("info", [:], id)
                guard wanted() else { return }
                if let info, let chat = SearchRecentChat(id, info: info) { found.append(chat) }
            }
            guard wanted() else { return }
            self.rows = found
            self.busy = false
        }
        return work
    }
}

enum SearchMedia {
    /// Every plain gallery can reach its first server page, irrespective of the saved result count.
    static func offersOlder(loaded: Bool, failed: Bool, cursor: String?, encrypted: Bool) -> Bool {
        loaded && !failed && cursor == nil && !encrypted
    }

    static func startsAutomatically(loaded: Bool, failed: Bool, cursor: String?, encrypted: Bool, count: Int) -> Bool {
        offersOlder(loaded: loaded, failed: failed, cursor: cursor, encrypted: encrypted) && count < 30
    }
}

private func searchIdentity(_ row: [String: Any]) -> String? {
    let id = (row["id"] as? String) ?? (row["thread"] as? String) ?? ""
    guard !id.isEmpty else { return nil }
    return ((row["thread"] as? String) ?? "") + "\u{0}" + id
}

private func searchUnique(_ rows: [[String: Any]]) -> [[String: Any]] {
    var seen = Set<String>()
    return rows.filter { row in searchIdentity(row).map { seen.insert($0).inserted } ?? false }
}

/// Cursor pagination for saved messages or a saved gallery, with exactly one page in flight.
@MainActor final class SearchPages: ObservableObject {
    @Published private(set) var rows: [[String: Any]] = []
    @Published private(set) var cursor: String?
    @Published private(set) var busy = false
    @Published private(set) var loaded = false
    @Published private(set) var failed = false
    private(set) var key: SearchKey?
    private var bridge: SearchBridge?
    private var ticket = UUID()
    private var work: Task<Void, Never>?
    private var consumed = Set<String>()
    private var retryRefresh = false

    func shows(_ key: SearchKey?) -> Bool { key != nil && key == self.key && bridge?.current() == true }

    func clear() {
        work?.cancel()
        ticket = UUID()
        key = nil
        bridge = nil
        rows = []
        cursor = nil
        consumed = []
        retryRefresh = false
        (busy, loaded, failed) = (false, false, false)
    }

    @discardableResult func start(_ key: SearchKey, _ bridge: SearchBridge, debounce: Bool = true) -> Task<Void, Never> {
        clear()
        self.key = key
        self.bridge = bridge
        let mine = ticket, previous = work
        busy = true
        work = Task {
            await previous?.value
            guard self.wants(mine, bridge) else { return }
            do {
                if debounce { try await bridge.debounce() }
                try await self.read(nil, key, bridge, mine)
            } catch { self.finishFailure(mine, bridge) }
        }
        return work!
    }

    /// Keep the current list on screen until all previously visited pages have refreshed.
    /// Let a pending More tap finish first so a sync cannot undo the user's request.
    func refresh(_ key: SearchKey, _ bridge: SearchBridge) async {
        guard shows(key) else { await start(key, bridge, debounce: !key.query.isEmpty).value; return }
        let mine = ticket
        if busy { await work?.value }
        guard wants(mine, bridge), !busy else { return }
        await refreshLoaded(key, bridge).value
    }

    private func refreshLoaded(_ key: SearchKey, _ bridge: SearchBridge) -> Task<Void, Never> {
        let mine = ticket, depth = consumed.count + 1
        (busy, failed, retryRefresh) = (true, false, true)
        work = Task {
            do { try await self.read(nil, key, bridge, mine, depth: depth) }
            catch { self.finishFailure(mine, bridge) }
        }
        return work!
    }

    @discardableResult func next() -> Task<Void, Never>? {
        guard !busy, let key, let bridge, bridge.current(), let cursor else { return nil }
        let mine = ticket
        (busy, failed) = (true, false)
        work = Task {
            do { try await self.read(cursor, key, bridge, mine) }
            catch { self.finishFailure(mine, bridge) }
        }
        return work
    }

    func retry() {
        guard !busy, let key, let bridge else { return }
        if retryRefresh { _ = refreshLoaded(key, bridge) }
        else if cursor != nil { next() } else { start(key, bridge, debounce: false) }
    }

    private func wants(_ mine: UUID, _ bridge: SearchBridge) -> Bool {
        mine == ticket && !Task.isCancelled && bridge.current()
    }

    private func read(_ after: String?, _ key: SearchKey, _ bridge: SearchBridge, _ mine: UUID, depth: Int = 1) async throws {
        var visited = after == nil ? Set<String>() : consumed
        var result = after == nil ? [] : rows
        var next = after
        var fields: [String: Any] = ["limit": key.tab == nil ? 40 : 60]
        if let tab = key.tab { fields["tab"] = tab } else { fields["query"] = key.query }
        for _ in 0..<depth {
            guard wants(mine, bridge) else { return }
            if let next { visited.insert(next); fields["cursor"] = next }
            let answer = try await bridge.ask(key.tab == nil ? "search" : "gallery", fields, key.thread)
            guard wants(mine, bridge) else { return }
            guard let found = answer["rows"] as? [[String: Any]] else { throw SearchFailure.answer }
            next = (answer["cursor"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            if let next, visited.contains(next) { throw SearchFailure.answer }
            result += found
            if next == nil { break }
        }
        consumed = visited
        rows = searchUnique(result)
        cursor = next
        (busy, loaded, failed, retryRefresh) = (false, true, false, false)
    }

    private func finishFailure(_ mine: UUID, _ bridge: SearchBridge) {
        guard wants(mine, bridge) else { return }
        (busy, loaded, failed) = (false, true, true)
    }
}

/// The native message search and media visit both return cumulative rows and an opaque handle.
/// Old opens finish and close before a replacement starts, including a fast A → B → A tab change.
@MainActor final class SearchRemote: ObservableObject {
    enum Phase: Equatable { case idle, loading, done, failed, unsupported }
    @Published private(set) var rows: [[String: Any]] = []
    @Published private(set) var phase: Phase = .idle
    @Published private(set) var more = false
    private(set) var key: SearchKey?
    private var bridge: SearchBridge?
    private var handle: Int?
    private var ticket = UUID()
    private var work: Task<Void, Never>?

    var busy: Bool { phase == .loading }
    var asked: Bool { phase != .idle }
    /// Held media tokens belong to this visit until clear or a replacement start.
    var visit: Int? { key?.tab == nil ? nil : handle }
    func shows(_ key: SearchKey?) -> Bool { key != nil && key == self.key && bridge?.current() == true }
    var canLoadMore: Bool { !busy && phase != .unsupported && more && handle != nil }

    @discardableResult func clear() -> Task<Void, Never> {
        let previous = work, oldKey = key, oldBridge = bridge, oldHandle = handle
        previous?.cancel()
        ticket = UUID()
        key = nil
        bridge = nil
        handle = nil
        rows = []
        (phase, more) = (.idle, false)
        work = Task {
            await previous?.value
            if let oldKey, let oldBridge, let oldHandle {
                await oldBridge.close(oldKey.tab == nil ? "search_server_close" : "media_server_close", oldHandle, oldKey.thread)
            }
        }
        return work!
    }

    @discardableResult func start(_ key: SearchKey, _ bridge: SearchBridge) -> Task<Void, Never>? {
        guard bridge.current(), bridge.online(), !key.encrypted,
              key.tab.map({ (0...2).contains($0) }) ?? key.canSearchServer else { return nil }
        clear()
        self.key = key
        self.bridge = bridge
        let mine = ticket, previous = work
        phase = .loading
        work = Task {
            await previous?.value
            guard self.wants(mine, bridge) else { return }
            do {
                // This short native open must return its handle even if the owning task is cancelled.
                // Model.ask otherwise drops a cancelled answer, making the handle impossible to close.
                let opening = Task { () async throws -> [String: Any] in
                    guard self.wants(mine, bridge), bridge.online() else { throw CancellationError() }
                    return try await bridge.ask(key.tab == nil ? "search_server" : "media_server",
                        key.tab == nil ? ["query": key.query] : [:], key.thread)
                }
                let answer = try await opening.value
                guard let number = answer[key.tab == nil ? "search" : "visit"] as? Int, number > 0 else { throw SearchFailure.answer }
                guard self.wants(mine, bridge) else {
                    await bridge.close(key.tab == nil ? "search_server_close" : "media_server_close", number, key.thread)
                    return
                }
                self.handle = number
                if key.tab != nil { try await self.requestMore(number, key, bridge, mine) }
                else { try await self.poll(number, key, bridge, mine) }
            } catch { self.finishFailure(mine, bridge) }
        }
        return work
    }

    @discardableResult func next() -> Task<Void, Never>? {
        guard canLoadMore, let key, let bridge, bridge.current(), bridge.online(), let handle else { return nil }
        let mine = ticket
        phase = .loading
        work = Task {
            do { try await self.requestMore(handle, key, bridge, mine) }
            catch { self.finishFailure(mine, bridge) }
        }
        return work
    }

    func retry() {
        guard !busy, let key, let bridge else { return }
        if canLoadMore { next() } else { start(key, bridge) }
    }

    /// A sync can withdraw server-only rows. Reread the visit without requesting another page.
    @discardableResult func refresh() -> Task<Void, Never>? {
        guard let key, key.tab != nil, let bridge, bridge.current(), let handle else { return nil }
        if busy { return work }
        let mine = ticket
        phase = .loading
        work = Task {
            do {
                let answer = try await bridge.ask("media_server_result", ["visit": handle, "list": key.tab!], key.thread)
                guard self.wants(mine, bridge) else { return }
                guard let state = answer["state"] as? String, ["done", "failed", "unsupported"].contains(state),
                      let rows = answer["rows"] as? [[String: Any]] else { throw SearchFailure.answer }
                self.rows = state == "unsupported" ? [] : searchUnique(rows)
                self.more = state != "unsupported" && answer["more"] as? Bool == true
                self.phase = state == "done" ? .done : state == "unsupported" ? .unsupported : .failed
            } catch {
                guard self.wants(mine, bridge) else { return }
                self.rows = []
                self.finishFailure(mine, bridge)
            }
        }
        return work
    }

    private func wants(_ mine: UUID, _ bridge: SearchBridge) -> Bool {
        mine == ticket && !Task.isCancelled && bridge.current()
    }

    private func requestMore(_ number: Int, _ key: SearchKey, _ bridge: SearchBridge, _ mine: UUID) async throws {
        guard wants(mine, bridge), bridge.online() else { throw SearchFailure.unavailable }
        let fields: [String: Any] = key.tab.map { ["visit": number, "list": $0] } ?? ["search": number]
        _ = try await bridge.ask(key.tab == nil ? "search_server_more" : "media_server_more", fields, key.thread)
        guard wants(mine, bridge) else { return }
        // A refused start may mean the list already ended or became unsupported. Read its actual state.
        try await poll(number, key, bridge, mine)
    }

    private func poll(_ number: Int, _ key: SearchKey, _ bridge: SearchBridge, _ mine: UUID) async throws {
        for _ in 0..<140 {
            guard wants(mine, bridge), bridge.online() else { throw SearchFailure.unavailable }
            try await bridge.pause()
            guard wants(mine, bridge) else { return }
            let fields: [String: Any] = key.tab.map { ["visit": number, "list": $0] } ?? ["search": number]
            let answer = try await bridge.ask(key.tab == nil ? "search_server_result" : "media_server_result", fields, key.thread)
            guard wants(mine, bridge) else { return }
            let state = answer["state"] as? String
            if state == "pending" { continue }
            guard ["done", "failed", "unsupported"].contains(state ?? ""),
                  let found = answer["rows"] as? [[String: Any]] else { throw SearchFailure.answer }
            let unique = searchUnique(found)
            if state != "failed" || !unique.isEmpty { rows = unique }
            more = answer["more"] as? Bool ?? false
            phase = state == "done" ? .done : state == "unsupported" ? .unsupported : .failed
            if phase == .unsupported { rows = []; more = false }
            return
        }
        throw SearchFailure.unavailable
    }

    private func finishFailure(_ mine: UUID, _ bridge: SearchBridge) {
        guard wants(mine, bridge) else { return }
        phase = .failed
    }
}

/// A server chat hit keeps the query; a message hit keeps its exact message ID.
struct SearchTarget: Equatable {
    enum Destination: Equatable { case results, chat, recent }
    let thread: String
    let message: String?
    let query: String
    let saved: Bool
    /// Filtered chats and recent destinations open the chat itself, without a retained query.
    var destination: Destination = .results
    var direct: Bool { destination != .results }
}

/// Resolve unsaved server hits through the existing history lookup before leaving the results.
@MainActor final class SearchOpening: ObservableObject {
    @Published private(set) var busy = false
    private var ticket = UUID()
    private var work: Task<Void, Never>?

    func clear() { work?.cancel(); ticket = UUID(); busy = false }

    @discardableResult func start(_ target: SearchTarget, _ bridge: SearchBridge,
                                 remember: ((String) -> Void)? = nil,
                                 done: @escaping (SearchTarget, [String: Any]?) -> Void) -> Task<Void, Never>? {
        guard !busy, bridge.current(), !target.thread.isEmpty,
              !target.direct || target.message == nil && target.saved && SearchChatHistory.valid(target.thread),
              target.message == nil || target.saved || bridge.online() else { return nil }
        clear()
        let mine = ticket
        busy = true
        work = Task {
            let wanted = { mine == self.ticket && !Task.isCancelled && bridge.current() }
            guard wanted() else { return }
            do {
                let info = try await bridge.ask("info", [:], target.thread)
                guard wanted() else { return }
                if target.destination == .recent && SearchRecentChat(target.thread, info: info) == nil { throw SearchFailure.unavailable }
                if let id = target.message {
                    // The native reader throws when a server hit has no local anchor yet.
                    let local = (try? await bridge.ask("from", ["message": id, "limit": 1], target.thread)) ?? [:]
                    guard wanted() else { return }
                    if !Self.contains(id, thread: target.thread, in: local) {
                        guard bridge.online(), info["encrypted"] as? Bool != true else { throw SearchFailure.unavailable }
                        var answer = try await bridge.ask("find", ["message": id], target.thread)
                        guard wanted() else { return }
                        for _ in 0..<160 where answer["state"] as? Int == 0 {
                            try await bridge.pause()
                            guard wanted(), bridge.online() else { throw SearchFailure.unavailable }
                            answer = try await bridge.ask("found", ["message": id], target.thread)
                            guard wanted() else { return }
                        }
                        guard answer["state"] as? Int == 1 else { throw SearchFailure.unavailable }
                        let loaded = try await bridge.ask("from", ["message": id, "limit": 1], target.thread)
                        guard wanted() else { return }
                        guard Self.contains(id, thread: target.thread, in: loaded) else { throw SearchFailure.unavailable }
                    }
                }
                guard wanted() else { return }
                self.busy = false
                if SearchRecentChat(target.thread, info: info) != nil { remember?(target.thread) }
                done(target, info)
            } catch {
                guard wanted() else { return }
                self.busy = false
                done(target, nil)
            }
        }
        return work
    }

    private static func contains(_ id: String, thread: String, in answer: [String: Any]) -> Bool {
        (answer["rows"] as? [[String: Any]] ?? []).contains {
            $0["id"] as? String == id && ($0["thread"] as? String) == thread
        }
    }
}
