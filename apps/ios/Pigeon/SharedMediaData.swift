import Foundation
import CoreFoundation
#if canImport(Combine)
import Combine
#endif

/// An entry is scoped to its gallery and, for server results, the native visit holding its references.
struct SharedMediaTarget: Equatable {
    let key: SearchKey
    let id, kind: String
    let saved: Bool
    let visit: Int?

    init?(_ row: [String: Any], key: SearchKey, visit: Int? = nil) {
        guard !key.thread.isEmpty, let id = row["id"] as? String, !id.isEmpty, row["thread"] as? String == key.thread,
              let kind = row["kind"] as? String, SharedMediaPolicy.accepts(kind, tab: key.tab),
              row["unsent"] as? Bool != true, row["event"] as? Bool != true,
              visit == nil || (visit! > 0 && !key.encrypted),
              visit == nil || row["saved"] is Bool else { return nil }
        self.key = key
        self.id = id
        self.kind = kind
        self.saved = visit == nil || row["saved"] as? Bool == true
        self.visit = visit
    }

    func matches(_ row: [String: Any]) -> Bool {
        SharedMediaTarget(row, key: key, visit: visit) == self
    }
}

enum SharedMediaPolicy {
    static func accepts(_ kind: String, tab: Int?) -> Bool {
        switch tab {
        case 0: return ["Image", "Camera", "Video", "Gif"].contains(kind)
        case 1: return ["Document", "Audio", "Voice"].contains(kind)
        case 2: return kind == "Text"
        default: return false
        }
    }

    /// Addresses belong only to Links. A media row's URL can never become a download or a browser action.
    static func link(_ row: [String: Any], key: SearchKey) -> URL? {
        guard key.tab == 2, SharedMediaTarget(row, key: key) != nil,
              let value = row["url"] as? String, !value.isEmpty,
              !value.unicodeScalars.contains(where: { CharacterSet.whitespacesAndNewlines.union(.controlCharacters).contains($0) }),
              let parts = URLComponents(string: value), ["http", "https"].contains(parts.scheme?.lowercased() ?? ""),
              let host = parts.host, !host.isEmpty, parts.user == nil, parts.password == nil else { return nil }
        return parts.url
    }

    /// The native parts answer names the current kind and its opaque positive tokens, never direct URLs.
    static func hasReference(_ answer: [String: Any], for target: SharedMediaTarget) -> Bool {
        guard answer["kind"] as? String == target.kind, answer["encrypted"] as? Bool == false,
              let first = (answer["parts"] as? [[String: Any]])?.first,
              let kind = first["kind"] as? String, accepts(kind, tab: target.key.tab),
              let number = first["token"] as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
              let token = first["token"] as? Int, token > 0 else { return false }
        return true
    }

    /// Native gallery order is authoritative. Sort only the server portion, omitting local duplicates.
    static func older(_ server: [[String: Any]], saved: [[String: Any]]) -> [[String: Any]] {
        var ids = Set(saved.compactMap { $0["id"] as? String })
        return server.filter { row in
            guard let id = row["id"] as? String, !id.isEmpty else { return false }
            return ids.insert(id).inserted
        }.sorted { a, b in
            let first = time(a), next = time(b)
            return first == next ? (a["id"] as? String ?? "") > (b["id"] as? String ?? "") : first > next
        }
    }

    /// Android's merge inserts server neighbours without reordering the saved pages or their equal-time ties.
    static func merge(saved: [[String: Any]], server: [[String: Any]]) -> [[String: Any]] {
        let remote = older(server, saved: saved)
        var result: [[String: Any]] = [], next = 0
        for row in saved {
            while next < remote.count && time(remote[next]) > time(row) { result.append(remote[next]); next += 1 }
            result.append(row)
        }
        result.append(contentsOf: remote.dropFirst(next))
        return result
    }

    private static func time(_ row: [String: Any]) -> Double { (row["at"] as? NSNumber)?.doubleValue ?? 0 }
}

/// Rechecks are read only. `contains` must also check that the same visit still owns the entry.
@MainActor struct SharedMediaAccess {
    enum Failure: Error { case unavailable }
    let bridge: SearchBridge
    var contains: (SharedMediaTarget) -> Bool

    func current(_ target: SharedMediaTarget) -> Bool {
        !Task.isCancelled && bridge.current() && contains(target)
    }

    func resolve(_ target: SharedMediaTarget) async throws -> [String: Any] {
        guard current(target), target.saved || target.key.tab == 2 || bridge.online() else { throw Failure.unavailable }
        var row: [String: Any] = [:]
        if let visit = target.visit {
            let answer = try await bridge.ask("media_server_result", ["visit": visit, "list": target.key.tab!], target.key.thread)
            guard current(target), ["idle", "pending", "done", "failed"].contains(answer["state"] as? String ?? ""),
                  let found = (answer["rows"] as? [[String: Any]])?.first(where: { target.matches($0) }) else { throw Failure.unavailable }
            row = found
        }
        if target.key.tab == 2 {
            guard SharedMediaPolicy.link(row, key: target.key) != nil else { throw Failure.unavailable }
            return row
        }
        if target.saved {
            let answer = try await bridge.ask("from", ["message": target.id, "limit": 1], target.key.thread)
            guard current(target), let found = (answer["rows"] as? [[String: Any]])?.first(where: {
                $0["id"] as? String == target.id && $0["thread"] as? String == target.key.thread
            }), SharedMediaTarget(found, key: target.key)?.kind == target.kind else { throw Failure.unavailable }
            row = found
        }
        // Saved rows were just checked in storage. They also work offline and in the synthetic demo,
        // where there is no live session to answer parts. Only server-only rows need a held reference.
        if !target.saved {
            let answer = try await bridge.ask("parts", ["message": target.id], target.key.thread)
            guard current(target), bridge.online(), SharedMediaPolicy.hasReference(answer, for: target) else { throw Failure.unavailable }
        }
        guard current(target) else { throw Failure.unavailable }
        return row
    }
}

struct SharedMediaOpened: Identifiable {
    let id = UUID()
    let target: SharedMediaTarget
    let row: [String: Any]
    let file: URL?
}

/// A second tap, dismissal, tab change or account change can cancel any step, including a file transfer.
@MainActor final class SharedMediaOpening: ObservableObject {
    @Published private(set) var busy = false
    private(set) var target: SharedMediaTarget?
    private var ticket = UUID()
    private var work: Task<Void, Never>?
    private var cancel: (() -> Void)?

    func clear() {
        work?.cancel(); work = nil
        cancel?(); cancel = nil
        ticket = UUID(); busy = false; target = nil
    }

    @discardableResult func start(_ target: SharedMediaTarget, access: SharedMediaAccess,
                                 fetch: (([String: Any]) async -> URL?)? = nil, cancel: (() -> Void)? = nil,
                                 done: @escaping (SharedMediaOpened?) -> Void) -> Task<Void, Never>? {
        guard !busy, access.current(target), target.saved || target.key.tab == 2 || access.bridge.online() else { return nil }
        clear()
        let mine = ticket
        busy = true
        self.target = target
        self.cancel = cancel
        work = Task {
            defer {
                if mine == self.ticket { self.busy = false; self.target = nil; self.cancel?(); self.cancel = nil }
            }
            let wanted = { mine == self.ticket && access.current(target) }
            guard wanted() else { return }
            do {
                var row = try await access.resolve(target)
                guard wanted() else { return }
                var file: URL?
                if let fetch {
                    file = await fetch(row)
                    guard wanted() else { return }
                    guard let file, file.isFileURL else { throw SharedMediaAccess.Failure.unavailable }
                    // A download may finish after an unsend. Never preview its stale cached copy.
                    row = try await access.resolve(target)
                }
                guard wanted() else { return }
                self.busy = false; self.cancel = nil
                done(SharedMediaOpened(target: target, row: row, file: file))
            } catch {
                guard wanted() else { return }
                self.busy = false; self.cancel = nil
                done(nil)
            }
        }
        return work
    }
}
