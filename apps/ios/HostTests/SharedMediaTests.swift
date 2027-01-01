import Foundation

/// The production gallery access path with synthetic native answers and explicitly suspended calls only.
@main @MainActor enum SharedMediaTests {
    private static var checks = 0
    private struct Failure: Error, CustomStringConvertible { let description: String }
    private static func expect(_ condition: @autoclosure () -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if !condition() { throw Failure(description: "Line \(line): \(words)") }
    }

    private nonisolated static func key(tab: Int = 0, generation: Int = 1, session: Int? = 123, encrypted: Bool = false) -> SearchKey {
        SearchKey(account: "synthetic-account", inbox: "/synthetic/inbox", thread: "synthetic-chat", query: "", generation: generation, session: session, tab: tab, encrypted: encrypted)
    }
    private nonisolated static func row(_ id: String = "synthetic-photo", kind: String = "Image", saved: Bool = false, at: Int = 100) -> [String: Any] {
        ["id": id, "thread": "synthetic-chat", "kind": kind, "saved": saved, "at": at, "name": kind == "Document" ? "Synthetic.pdf" : ""]
    }
    private static func parts(_ kind: String = "Image", token: Any = 500_000_001) -> [String: Any] {
        ["kind": kind, "encrypted": false, "parts": [["token": token, "kind": kind, "name": "Synthetic"]]]
    }
    private static func ids(_ rows: [[String: Any]]) -> [String] { rows.compactMap { $0["id"] as? String } }
    private static func snapshot(_ rows: [[String: Any]], state: String = "done", more: Bool = false) -> [String: Any] {
        ["state": state, "rows": rows, "more": more]
    }

    @MainActor private final class Gate {
        var waiting = false
        private var continuation: CheckedContinuation<Void, Never>?
        func wait() async { waiting = true; await withCheckedContinuation { continuation = $0 } }
        func release() { continuation?.resume(); continuation = nil }
    }

    @MainActor private final class Fixture {
        struct Call { let operation: String, fields: [String: Any], thread: String }
        let scope: SearchKey
        var active: SearchKey?
        var visit: Int? = 71
        var present = true, online = true
        var rows: [[String: Any]], calls: [Call] = [], closed: [Int] = []
        var gate: Gate?, suspend: String?
        var override: ((String, [String: Any], String) async throws -> [String: Any])?

        init(_ scope: SearchKey = key(), rows: [[String: Any]] = [row()]) { self.scope = scope; active = scope; self.rows = rows }
        var bridge: SearchBridge {
            SearchBridge(current: { self.active == self.scope }, online: { self.online }, ask: { operation, fields, thread in
                self.calls.append(Call(operation: operation, fields: fields, thread: thread))
                if self.suspend == operation { await self.gate?.wait() }
                if let override = self.override { return try await override(operation, fields, thread) }
                switch operation {
                case "media_server": return ["visit": self.visit ?? 0]
                case "media_server_more": return ["started": true]
                case "media_server_result": return snapshot(self.rows)
                case "parts": return parts(self.rows.first?["kind"] as? String ?? "Image")
                case "from": return ["rows": self.rows]
                default: throw Failure(description: "Unexpected operation: " + operation)
                }
            }, close: { _, number, _ in self.closed.append(number) }, debounce: {}, pause: { await Task.yield() })
        }
        var access: SharedMediaAccess {
            SharedMediaAccess(bridge: bridge, contains: { target in
                self.present && target.key == self.scope && (target.visit == nil || target.visit == self.visit)
            })
        }
        func target(saved: Bool = false) -> SharedMediaTarget { SharedMediaTarget(rows[0], key: scope, visit: saved ? nil : visit)! }
    }

    private static func until(_ ready: () -> Bool, line: Int = #line) async throws {
        for _ in 0..<10_000 { if ready() { return }; await Task.yield() }
        throw Failure(description: "Line \(line): synthetic operation did not reach its gate")
    }
    private static func refused(_ target: SharedMediaTarget, by access: SharedMediaAccess) async throws {
        do { _ = try await access.resolve(target) }
        catch { checks += 1; return }
        throw Failure(description: "A stale or unsafe reference resolved")
    }

    static func main() async throws {
        try policy()
        try ordering()
        try await directMedia()
        try await savedAndDemo()
        try await unavailable()
        try await links()
        try await cancellation()
        try await downloads()
        try await visits()
        print("Shared media: \(checks) synthetic checks passed")
    }

    private static func policy() throws {
        for (tab, kinds) in [(0, ["Image", "Camera", "Video", "Gif"]), (1, ["Document", "Voice", "Audio"]), (2, ["Text"])] {
            for kind in kinds {
                try expect(SharedMediaTarget(row(kind: kind), key: key(tab: tab), visit: 71) != nil, "the native ordinary kind belongs to the selected list")
            }
        }
        for kind in ["ViewOnce", "OncePhoto", "OnceVideo", "ReplayPhoto", "ReplayVideo", "ViewedPhoto", "ViewedVideo", "Other", "Sticker", "Text", ""] {
            for tab in 0...1 {
                try expect(SharedMediaTarget(row(kind: kind), key: key(tab: tab), visit: 71) == nil, "ephemeral, opened, unknown and non-media kinds cannot open through media or files")
            }
        }
        var invalid = row(); invalid["thread"] = "different-chat"
        try expect(SharedMediaTarget(invalid, key: key(), visit: 71) == nil, "thread IDs are checked, never rewritten")
        invalid = row(); invalid["id"] = ""
        try expect(SharedMediaTarget(invalid, key: key(), visit: 71) == nil, "missing IDs cannot select a cached file")
        for flag in ["unsent", "event"] {
            invalid = row(); invalid[flag] = true
            try expect(SharedMediaTarget(invalid, key: key(), visit: 71) == nil, "withdrawn rows cannot construct a target")
        }
        invalid = row(); invalid["saved"] = nil
        try expect(SharedMediaTarget(invalid, key: key(), visit: 71) == nil, "the exact server schema requires a saved flag")
        try expect(SharedMediaTarget(row(), key: key(encrypted: true), visit: 71) == nil, "plain held references cannot cross into encrypted galleries")
        try expect(SharedMediaTarget(row(), key: key(), visit: 0) == nil, "a closed visit has no references")
        let target = SharedMediaTarget(row(), key: key(), visit: 71)!
        try expect(SharedMediaPolicy.hasReference(parts(), for: target), "native positive opaque part tokens allow direct viewing")
        for token: Any in [0, -1, "71", 1.5, true, NSNull()] {
            try expect(!SharedMediaPolicy.hasReference(parts(token: token), for: target), "invalid and coerced tokens cannot authorize a fetch")
        }
        var changed = parts(); changed["encrypted"] = true
        try expect(!SharedMediaPolicy.hasReference(changed, for: target), "a changed route fails closed")
        changed = parts(); changed["parts"] = [] as [[String: Any]]
        try expect(!SharedMediaPolicy.hasReference(changed, for: target), "an unreferenced media row cannot open by its URL")
        changed = parts(); changed["parts"] = [["kind": "OncePhoto", "token": 71]]
        try expect(!SharedMediaPolicy.hasReference(changed, for: target), "the actual part kind is ordinary as well as the message kind")
        try expect(!SharedMediaPolicy.hasReference(parts("Video"), for: target), "a changed message kind needs a new user selection")
    }

    private static func ordering() throws {
        let local = [row("local-z", at: 200), row("local-a", at: 200), row("local-old", at: 90)]
        let remote = [row("server-b", at: 120), row("local-z", at: 900), row("server-new", at: 300), row("server-tie", at: 200), row("unknown-time", at: 0), row("server-a", at: 120), row("server-b", at: 120)]
        try expect(ids(SharedMediaPolicy.older(remote, saved: local)) == ["server-new", "server-tie", "server-b", "server-a", "unknown-time"], "server rows sort by time and ID, with duplicates omitted")
        let merged = SharedMediaPolicy.merge(saved: local, server: remote)
        try expect(ids(merged) == ["server-new", "local-z", "local-a", "server-tie", "server-b", "server-a", "local-old", "unknown-time"], "viewer neighbours include server rows without changing native saved tie order")
        try expect(ids(SharedMediaPolicy.merge(saved: local, server: [])) == ids(local), "the saved and demo gallery order remains untouched")
    }

    private static func directMedia() async throws {
        for (tab, kind) in [(0, "Image"), (0, "Video"), (0, "Gif"), (1, "Document"), (1, "Audio"), (1, "Voice")] {
            let f = Fixture(key(tab: tab), rows: [row(kind: kind)])
            // Even if a malformed/old bridge supplied a URL, media is opened only by its opaque parts.
            f.rows[0]["url"] = "https://example.invalid/arbitrary"
            let target = f.target(), opener = SharedMediaOpening()
            var result: SharedMediaOpened?
            await opener.start(target, access: f.access) { result = $0 }?.value
            try expect(result?.row["id"] as? String == target.id && result?.row["kind"] as? String == kind && result?.file == nil, "an unsaved native item opens directly with its correct media kind")
            try expect(f.calls.map(\.operation) == ["media_server_result", "parts"], "direct media never fetches history, jumps to chat, or sends anything")
            try expect(f.calls[0].fields["visit"] as? Int == 71 && f.calls[0].fields["list"] as? Int == tab, "validation reads the original visit and list")
            try expect(f.calls.allSatisfy { $0.thread == target.key.thread } && f.calls[1].fields["message"] as? String == target.id, "parts are read for the exact account-scoped message and chat")
            try expect(SharedMediaPolicy.link(result!.row, key: target.key) == nil && !opener.busy, "media rows cannot become browser actions")
            try expect(f.closed.isEmpty, "opening a viewer or preview does not release its held references")
        }
    }

    private static func savedAndDemo() async throws {
        for encrypted in [false, true] {
            let f = Fixture(key(session: nil, encrypted: encrypted), rows: [row(saved: true)])
            f.online = false
            f.rows[0]["sender_name"] = "Synthetic sender"
            let target = f.target(saved: true)
            let found = try await f.access.resolve(target)
            try expect(found["sender_name"] as? String == "Synthetic sender" && f.calls.map(\.operation) == ["from"], "saved offline/demo rows keep their full metadata and work without live parts")
        }
        let f = Fixture(rows: [row(saved: true)]), target = SharedMediaTarget(row(saved: true), key: key(), visit: 71)!
        _ = try await f.access.resolve(target)
        try expect(f.calls.map(\.operation) == ["media_server_result", "from"], "a saved server row uses its fresh exact saved anchor for chat actions and cached playback")
        for invalid: [String: Any] in [row(kind: "OncePhoto", saved: true), row("other-id", saved: true), { var r = row(saved: true); r["unsent"] = true; return r }(), { var r = row(saved: true); r["thread"] = "other-chat"; return r }()] {
            f.override = { operation, _, _ in operation == "from" ? ["rows": [invalid]] : snapshot(f.rows) }
            try await refused(target, by: f.access)
        }
    }

    private static func unavailable() async throws {
        for state in ["done", "failed", "unsupported", "unknown"] {
            let f = Fixture(), target = f.target()
            f.override = { _, _, _ in snapshot([], state: state) }
            try await refused(target, by: f.access)
            try expect(f.calls.map(\.operation) == ["media_server_result"], "a missing entry never asks for cached parts")
        }
        for wrong in [row(kind: "OnceVideo"), row("different-id"), { var r = row(); r["thread"] = "wrong-chat"; return r }()] {
            let f = Fixture(), target = f.target()
            f.rows = [wrong]
            try await refused(target, by: f.access)
        }
        for response in [[:], parts(token: 0), parts("OncePhoto"), ["url": "https://example.invalid/raw.jpg"], ["kind": "Image", "encrypted": false, "parts": []]] {
            let f = Fixture(), target = f.target()
            f.override = { operation, _, _ in operation == "parts" ? response : snapshot(f.rows) }
            try await refused(target, by: f.access)
        }
        let offline = Fixture(), target = offline.target()
        offline.online = false
        let opener = SharedMediaOpening()
        try expect(opener.start(target, access: offline.access, done: { _ in }) == nil && offline.calls.isEmpty, "offline server-only media starts no work")
        offline.online = true; offline.visit = 72
        try expect(opener.start(target, access: offline.access, done: { _ in }) == nil, "a replacement visit invalidates held references before opening")
    }

    private static func links() async throws {
        let scope = key(tab: 2)
        var linked = row(kind: "Text"); linked["url"] = "https://example.invalid/synthetic?q=1#part"
        try expect(SharedMediaPolicy.link(linked, key: scope)?.host == "example.invalid", "actual Links rows may open HTTP(S) URLs")
        try expect(SharedMediaPolicy.link(linked, key: key()) == nil, "the tab alone blocks URLs on the media list")
        for value in ["javascript:alert(1)", "file:///synthetic/file", "data:text/plain,synthetic", "pigeon://compose", "//example.invalid/path", "https:///", "https://u:p@example.invalid", "https://example.invalid/ a", "https://example.invalid/\n", ""] {
            var invalid = linked; invalid["url"] = value
            try expect(SharedMediaPolicy.link(invalid, key: scope) == nil, "malformed and non-web addresses cannot leave the app")
        }
        let f = Fixture(scope, rows: [linked]), target = f.target()
        f.online = false
        let fresh = try await f.access.resolve(target)
        try expect(SharedMediaPolicy.link(fresh, key: scope) != nil && f.calls.map(\.operation) == ["media_server_result"], "links recheck visit membership without media downloads or history lookup")
    }

    private static func cancellation() async throws {
        for operation in ["media_server_result", "parts", "from"] {
            for change in ["cancel", "account", "lock", "tab", "session", "visit", "withdraw"] {
                let f = Fixture(), opener = SharedMediaOpening(), gate = Gate()
                f.gate = gate; f.suspend = operation
                let target = f.target(saved: operation == "from")
                var callbacks = 0
                let task = opener.start(target, access: f.access) { _ in callbacks += 1 }!
                try await until { gate.waiting }
                try expect(opener.busy && opener.start(target, access: f.access, done: { _ in }) == nil, "a second tap cannot overlap native validation")
                switch change {
                case "cancel": opener.clear()
                case "account": f.active = key(generation: 2)
                case "lock": f.active = nil
                case "tab": f.active = key(tab: 1)
                case "session": f.active = key(session: 456)
                case "visit": if target.visit != nil { f.visit = 72 } else { f.present = false }
                default: f.present = false
                }
                gate.release(); await task.value
                try expect(callbacks == 0 && !opener.busy && f.calls.last?.operation == operation, "\(change) after \(operation) drops stale results and releases the busy state")
            }
        }
        let f = Fixture(), opener = SharedMediaOpening(), gate = Gate()
        f.gate = gate; f.suspend = "parts"
        var callbacks = 0
        let old = opener.start(f.target(), access: f.access) { _ in callbacks += 100 }!
        try await until { gate.waiting }
        opener.clear(); f.suspend = nil
        let next = opener.start(f.target(), access: f.access) { _ in callbacks += 1 }!
        await next.value; gate.release(); await old.value
        try expect(callbacks == 1 && !opener.busy, "a cancelled old open cannot dismiss or complete a replacement")
    }

    private static func downloads() async throws {
        let f = Fixture(key(tab: 1), rows: [row(kind: "Document")]), opener = SharedMediaOpening()
        let target = f.target(), file = URL(fileURLWithPath: "/synthetic/account/Synthetic.pdf")
        var opened: SharedMediaOpened?, fetchedKind: String?
        await opener.start(target, access: f.access, fetch: { row in
            fetchedKind = row["kind"] as? String
            return file
        }) { opened = $0 }?.value
        try expect(fetchedKind == "Document", "the file helper receives validated media metadata")
        try expect(opened?.file == file && f.calls.map(\.operation) == ["media_server_result", "parts", "media_server_result", "parts"], "file preview follows a second exact reference check after download")

        var failures = 0, cancelled = 0
        await opener.start(target, access: f.access, fetch: { _ in
            f.rows = []; return file
        }, cancel: { cancelled += 1 }) { if $0 == nil { failures += 1 } }?.value
        try expect(failures == 1 && !opener.busy, "an unsend while a file is downloading cannot preview its stale local copy")

        f.rows = [row(kind: "Document")]
        await opener.start(target, access: f.access, fetch: { _ in URL(string: "https://example.invalid/file")! }) { if $0 == nil { failures += 1 } }?.value
        try expect(failures == 2, "preview only accepts a local file URL returned by the media layer")

        let gate = Gate()
        var callbacks = 0
        let task = opener.start(target, access: f.access, fetch: { _ in await gate.wait(); return file }, cancel: { cancelled += 1 }) { _ in callbacks += 1 }!
        try await until { gate.waiting }
        opener.clear(); opener.clear(); gate.release(); await task.value
        try expect(cancelled == 1 && callbacks == 0 && !opener.busy, "explicit cancel stops the file transfer once and suppresses a late preview")
    }

    private static func visits() async throws {
        let scope = key(), f = Fixture(), server = SearchRemote()
        await server.start(scope, f.bridge)?.value
        try expect(server.visit == 71 && server.rows.count == 1 && f.closed.isEmpty, "the native visit owns server media until explicit dismissal")
        f.rows = []
        let queued = f.calls.filter { $0.operation == "media_server_more" }.count
        await server.refresh()?.value
        try expect(server.rows.isEmpty && server.visit == 71 && f.closed.isEmpty, "a withdrawal refresh drops rows while keeping the current visit alive")
        try expect(f.calls.filter { $0.operation == "media_server_more" }.count == queued, "revalidation never implicitly asks for an older page")
        f.rows = [row("synthetic-older")]
        f.override = { operation, _, _ in
            try expect(operation == "media_server_result", "refresh only reads the existing visit")
            return snapshot(f.rows, more: true)
        }
        await server.refresh()?.value
        try expect(ids(server.rows) == ["synthetic-older"] && server.more && server.canLoadMore, "refresh preserves the native more state for a later explicit request")
        f.override = { _, _, _ in [:] }
        await server.refresh()?.value
        try expect(server.rows.isEmpty && server.phase == .failed && server.visit == 71, "unreadable visit snapshots cannot vouch for old display references")
        await server.clear().value
        try expect(server.visit == nil && f.closed == [71], "dismissal releases the captured native visit exactly once")

        let g = Fixture(), gate = Gate(), remote = SearchRemote()
        await remote.start(scope, g.bridge)?.value
        g.gate = gate; g.suspend = "media_server_result"
        let refresh = remote.refresh()!
        try await until { gate.waiting }
        g.active = key(generation: 2)
        let cleanup = remote.clear()
        gate.release(); await refresh.value; await cleanup.value
        try expect(remote.rows.isEmpty && remote.visit == nil && g.closed == [71], "an account change while refreshing cannot resurrect rows or close another visit")
    }
}
