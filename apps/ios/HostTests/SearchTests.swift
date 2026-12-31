import Foundation

/// Production search controllers with generated rows and suspended fake bridge calls only.
@main @MainActor enum SearchTests {
    private static var checks = 0
    private struct Failure: Error, CustomStringConvertible { let description: String }

    private static func expect(_ condition: @autoclosure () -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if !condition() { throw Failure(description: "Line \(line): \(message)") }
    }

    private static func key(query: String = "generated query", thread: String = "", tab: Int? = nil,
                            generation: Int = 1, encrypted: Bool = false) -> SearchKey {
        SearchKey(account: "generated-account", inbox: "/generated/inbox", thread: thread,
                  query: query, generation: generation, session: 123, tab: tab, encrypted: encrypted)
    }

    private static func rows(_ numbers: Range<Int>, thread: String = "generated-chat") -> [[String: Any]] {
        numbers.map { ["id": "generated-\($0)", "thread": thread, "body": "generated query \($0)", "at": 1_700_000_000_000 - $0] }
    }

    private static func ids(_ rows: [[String: Any]]) -> [String] { rows.compactMap { $0["id"] as? String } }
    private static func remote(_ rows: [[String: Any]], more: Bool = false, state: String = "done") -> [String: Any] {
        ["state": state, "rows": rows, "more": more]
    }

    @MainActor private final class Gate {
        var waiting = false
        private var continuation: CheckedContinuation<Void, Never>?
        func wait() async {
            waiting = true
            await withCheckedContinuation { continuation = $0 }
        }
        func release() { continuation?.resume(); continuation = nil }
    }

    @MainActor private final class Fixture {
        struct Call { let operation: String, fields: [String: Any], thread: String }
        struct Closed { let scope: SearchKey, operation: String, number: Int, thread: String }
        var active: SearchKey?
        var online = true
        var calls: [Call] = []
        var closed: [Closed] = []
        var inflight = 0, peak = 0
        var answer: (String, [String: Any], String) async throws -> [String: Any] = { operation, _, _ in
            throw Failure(description: "Unexpected fake operation: " + operation)
        }
        var debounce: (() async throws -> Void)?
        var pause: (() async throws -> Void)?
        var closing: (() async -> Void)?

        init(_ key: SearchKey) { active = key }

        func bridge(_ scope: SearchKey) -> SearchBridge {
            SearchBridge(current: { self.active == scope }, online: { self.online }, ask: { operation, fields, thread in
                self.calls.append(Call(operation: operation, fields: fields, thread: thread))
                self.inflight += 1
                self.peak = max(self.peak, self.inflight)
                defer { self.inflight -= 1 }
                return try await self.answer(operation, fields, thread)
            }, close: { operation, number, thread in
                await self.closing?()
                self.closed.append(Closed(scope: scope, operation: operation, number: number, thread: thread))
            }, debounce: { try await self.debounce?() }, pause: {
                if let pause = self.pause { try await pause() } else { await Task.yield() }
            })
        }
    }

    private static func until(_ ready: () -> Bool, line: Int = #line) async throws {
        for _ in 0..<10_000 { if ready() { return }; await Task.yield() }
        throw Failure(description: "Line \(line): fake operation did not reach its gate")
    }

    static func main() async throws {
        try textAndMediaPolicy()
        try await savedPagination()
        try await chatRefresh()
        try await savedFailures()
        try await savedCancellation()
        try await serverPages()
        try await serverDisabledAndTimeout()
        try await remoteCancellation()
        try await mediaPagination()
        try await openingTargets()
        try await openingFailuresAndCancellation()
        print("Search: \(checks) synthetic regression checks passed")
    }

    private static func textAndMediaPolicy() throws {
        try expect(SearchKey.words(" \n generated query\t ") == "generated query", "one normalized query is used for saved pages, server pages and navigation")
        for text in ["ab", "é☕", String(repeating: "e\u{301}", count: 64), String(repeating: "🌿", count: 128)] {
            try expect(key(query: text).canSearchServer, "valid server text counts Unicode scalars")
        }
        for text in ["", "a", "a\nb", "ab\u{7F}", "ab\u{85}", String(repeating: "a", count: 129), String(repeating: "e\u{301}", count: 65)] {
            try expect(!key(query: text).canSearchServer, "short, long and control-containing queries cannot start server work")
        }
        try expect(!key(encrypted: true).canSearchServer, "encrypted conversation text stays local")
        try expect(key() != key(generation: 3), "a same-account round trip has a different search identity")
        let captured = key(thread: "generated-chat", tab: 1)
        let question = captured.question("media_server_close", ["visit": 7])
        try expect(question["account"] as? String == captured.account && question["inbox"] as? String == captured.inbox
            && question["session"] as? Int == captured.session, "cleanup carries the captured account, inbox and native session")
        try expect(question["thread"] as? String == captured.thread, "cleanup keeps the original conversation")
        for count in [0, 1, 29, 30, 31, 60, 121] {
            try expect(SearchMedia.offersOlder(loaded: true, failed: false, cursor: nil, encrypted: false), "the first older-media action remains reachable at \(count) saved results")
            try expect(SearchMedia.startsAutomatically(loaded: true, failed: false, cursor: nil, encrypted: false, count: count) == (count < 30), "automatic lookup is separate from the visible action")
        }
        for (loaded, failed, cursor, encrypted) in [(false, false, nil, false), (true, true, nil, false),
                                                  (true, false, "next", false), (true, false, nil, true)] {
            try expect(!SearchMedia.offersOlder(loaded: loaded, failed: failed, cursor: cursor, encrypted: encrypted), "loading, failed, unfinished and encrypted local galleries do not offer server paging")
        }
    }

    private static func savedPagination() async throws {
        let scope = key(), f = Fixture(key()), saved = SearchPages()
        let firstCursor = "opaque:40\n\"", secondCursor = "opaque:80"
        f.answer = { operation, fields, thread in
            try expect(operation == "search" && thread.isEmpty, "global saved search uses its existing native bridge")
            try expect(fields["query"] as? String == scope.query && fields["limit"] as? Int == 40, "every continuation repeats the original query and page size")
            switch fields["cursor"] as? String {
            case nil: return ["rows": rows(0..<40), "cursor": firstCursor]
            case firstCursor: return ["rows": rows(38..<80), "cursor": secondCursor]
            case secondCursor: return ["rows": rows(80..<93) + rows(92..<93) + [["id": ""]]]
            default: throw Failure(description: "Cursor was altered")
            }
        }
        await saved.start(scope, f.bridge(scope), debounce: false).value
        try expect(saved.loaded && !saved.busy && !saved.failed && saved.rows.count == 40 && saved.cursor == firstCursor, "the first 40 matches retain their continuation")
        let second = saved.next()
        try expect(second != nil && saved.next() == nil, "only one saved continuation can run")
        await second?.value
        try expect(saved.rows.count == 80 && saved.cursor == secondCursor, "overlapping page edges do not duplicate saved hits")
        await saved.next()?.value
        try expect(ids(saved.rows) == ids(rows(0..<93)), "all 93 synthetic saved hits remain in native order beyond the old 40-result cap")
        try expect(saved.cursor == nil && saved.next() == nil && !saved.failed, "the last page ends pagination")
        try expect(f.calls.count == 3 && f.calls[0].fields["cursor"] == nil, "the first page omits the cursor instead of sending a null/string sentinel")

        let thread = key(thread: "generated-chat"), local = Fixture(key(thread: "generated-chat"))
        local.answer = { operation, fields, requested in
            try expect(operation == "search" && requested == thread.thread && fields["query"] as? String == thread.query, "conversation search shares the same pager with its exact thread")
            return ["rows": rows(0..<1)]
        }
        await saved.start(thread, local.bridge(thread), debounce: false).value
        try expect(saved.rows.count == 1 && saved.cursor == nil, "a new scoped search replaces previous global results")
    }

    private static func chatRefresh() async throws {
        let scope = key(query: "", thread: "unread"), f = Fixture(scope), pages = SearchPages()
        let gate = Gate(), refreshGate = Gate()
        var pass = 0
        f.answer = { _, fields, _ in
            switch fields["cursor"] as? String {
            case nil:
                pass += 1
                if pass == 5 { return ["rows": rows(3..<5)] }
                return ["rows": rows(pass..<(pass + 40)), "cursor": "page-" + String(pass)]
            case "page-1": await gate.wait()
            case "page-2": await refreshGate.wait()
            case "page-3": throw Failure(description: "temporary error")
            case "page-4": break
            default: throw Failure(description: "reused an old continuation")
            }
            return ["rows": rows((pass + 40)..<(pass + 80)), "cursor": "tail-" + String(pass)]
        }
        await pages.refresh(scope, f.bridge(scope))
        let more = pages.next()
        try await until { gate.waiting }
        let sync = Task { await pages.refresh(scope, f.bridge(scope)) }
        await Task.yield()
        gate.release()
        await more?.value
        try await until { refreshGate.waiting }
        try expect(ids(pages.rows) == ids(rows(1..<81)), "refresh keeps both pages visible while waiting")
        refreshGate.release()
        await sync.value
        try expect(f.peak == 1 && ids(pages.rows) == ids(rows(2..<82)) && pages.cursor == "tail-2", "refresh uses a fresh chain after pending More")
        await pages.refresh(scope, f.bridge(scope))
        try expect(pages.failed && pages.cursor == "tail-2" && ids(pages.rows) == ids(rows(2..<82)), "partial failure keeps the complete previous list")
        pages.retry()
        try await until { !pages.busy }
        try expect(!pages.failed && pages.cursor == "tail-4" && ids(pages.rows) == ids(rows(4..<84)), "retry rebuilds the requested depth")
        await pages.refresh(scope, f.bridge(scope))
        try expect(pages.cursor == nil && ids(pages.rows) == ids(rows(3..<5)), "a shorter refreshed list drops vanished rows")
        let other = key(query: "", thread: "spam", generation: 2)
        f.active = other
        f.answer = { _, _, _ in ["rows": rows(100..<140), "cursor": "new"] }
        await pages.refresh(other, f.bridge(other))
        try expect(pages.shows(other) && pages.rows.count == 40 && pages.cursor == "new" && !pages.failed, "a different folder or owner starts at one page")
    }

    private static func savedFailures() async throws {
        let scope = key(), f = Fixture(key()), saved = SearchPages()
        var attempts = 0
        f.answer = { _, fields, _ in
            if fields["cursor"] == nil { return ["rows": rows(0..<40), "cursor": "continue"] }
            attempts += 1
            if attempts == 1 { throw Failure(description: "generated read failure") }
            if attempts == 2 { return ["rows": rows(40..<41), "cursor": "continue"] }
            return ["rows": rows(40..<45)]
        }
        await saved.start(scope, f.bridge(scope), debounce: false).value
        await saved.next()?.value
        try expect(saved.failed && saved.rows.count == 40 && saved.cursor == "continue" && !saved.busy, "read failure keeps earlier rows and the retry cursor")
        await saved.next()?.value
        try expect(saved.failed && saved.rows.count == 40 && saved.cursor == "continue", "a replayed cursor cannot create an automatic paging loop")
        saved.retry()
        try await until { !saved.busy }
        try expect(!saved.failed && saved.rows.count == 45 && saved.cursor == nil, "explicit retry recovers the same failed page without losing earlier results")
        f.answer = { _, _, _ in [:] }
        await saved.start(scope, f.bridge(scope), debounce: false).value
        try expect(saved.failed && saved.loaded, "malformed answers are failures rather than an empty successful search")
    }

    private static func savedCancellation() async throws {
        let a = key(query: "query A"), b = key(query: "query B"), f = Fixture(key(query: "query A")), saved = SearchPages(), gate = Gate()
        var first = true
        f.answer = { _, fields, _ in
            if first { first = false; await gate.wait(); return ["rows": rows(0..<40), "cursor": "obsolete"] }
            return ["rows": [["id": fields["query"] as! String, "thread": "generated-chat"]]]
        }
        let old = saved.start(a, f.bridge(a), debounce: false)
        try await until { gate.waiting }
        f.active = b
        let middle = saved.start(b, f.bridge(b), debounce: false)
        f.active = a
        let latest = saved.start(a, f.bridge(a), debounce: false)
        gate.release()
        await old.value; await middle.value; await latest.value
        try expect(ids(saved.rows) == ["query A"] && saved.cursor == nil, "a late first A response cannot overwrite a replacement A search")
        try expect(f.peak == 1 && f.calls.count == 2, "cancelled local pages settle before replacement queries or gallery tabs read")
        f.active = key(query: a.query, generation: 2)
        try expect(!saved.shows(a), "old rows are masked immediately at an account boundary")
        saved.clear()
        try expect(saved.rows.isEmpty && !saved.busy, "disappearing clears saved results")

        let delayed = Fixture(a), pause = Gate()
        delayed.debounce = { await pause.wait() }
        let task = saved.start(a, delayed.bridge(a))
        try await until { pause.waiting }
        saved.clear()
        pause.release()
        await task.value
        try expect(delayed.calls.isEmpty, "typing or disappearing during debounce makes no bridge call")
    }

    private static func serverPages() async throws {
        let scope = key(thread: "generated-chat"), f = Fixture(key(thread: "generated-chat")), search = SearchRemote()
        var answers = 0
        f.answer = { operation, fields, thread in
            try expect(thread == scope.thread, "server search stays on its captured thread")
            if operation == "search_server" { return ["search": 17] }
            try expect(fields["search"] as? Int == 17, "paging and polling use the same native search handle")
            if operation == "search_server_more" { return ["started": true] }
            try expect(operation == "search_server_result", "server paging uses the existing result operation")
            answers += 1
            switch answers {
            case 1: return ["state": "pending"]
            case 2: return remote(rows(0..<40), more: true)
            case 3: return remote([], more: true, state: "failed")
            default: return remote(rows(0..<81) + rows(80..<81))
            }
        }
        await search.start(scope, f.bridge(scope))?.value
        try expect(search.phase == .done && search.rows.count == 40 && search.more, "a pending first page is polled to completion")
        let page = search.next()
        try expect(page != nil && search.next() == nil, "a double tap cannot overlap server pages")
        await page?.value
        try expect(search.phase == .failed && search.rows.count == 40 && search.canLoadMore, "a later server failure preserves earlier hits and permits page retry")
        search.retry()
        try await until { !search.busy }
        try expect(search.phase == .done && search.rows.count == 81 && !search.more, "page retry uses the cumulative native answer once per hit")
        try expect(f.calls.filter { $0.operation == "search_server" }.count == 1, "retrying a failed continuation does not restart the whole search")
        await search.clear().value
        try expect(f.closed.count == 1 && f.closed[0].number == 17 && f.closed[0].operation == "search_server_close", "closing releases the native search handle")
    }

    private static func serverDisabledAndTimeout() async throws {
        let scope = key(), f = Fixture(key()), search = SearchRemote()
        f.online = false
        try expect(search.start(scope, f.bridge(scope)) == nil && f.calls.isEmpty, "offline server search has no work")
        f.online = true
        for invalid in [key(query: "a"), key(encrypted: true), key(query: "line\nbreak"), key(tab: 0, encrypted: true)] {
            f.active = invalid
            try expect(search.start(invalid, f.bridge(invalid)) == nil, "invalid text and encrypted media cannot open native server resources")
        }
        f.active = scope
        f.answer = { operation, _, _ in operation == "search_server" ? ["search": 21] : remote([], more: true, state: "unsupported") }
        await search.start(scope, f.bridge(scope))?.value
        try expect(search.phase == .unsupported && !search.more && search.next() == nil, "unsupported searches cannot offer more pages")
        await search.clear().value
        f.answer = { operation, _, _ in operation == "search_server" ? ["search": 22] : ["state": "pending"] }
        let before = f.calls.count
        await search.start(scope, f.bridge(scope))?.value
        try expect(search.phase == .failed && !search.busy && f.calls.count - before == 141, "polling has a finite timeout and leaves an explicit retry")
        await search.clear().value
    }

    private static func remoteCancellation() async throws {
        // Cover both a cancelled open (its handle is not known yet) and a cancelled result poll.
        for media in [false, true] {
            for suspendOpen in [false, true] {
                let a = key(query: "query A", thread: "generated-chat", tab: media ? 0 : nil)
                let b = key(query: "query B", thread: "generated-chat", tab: media ? 1 : nil)
                let f = Fixture(a), search = SearchRemote(), gate = Gate()
                var opens = 0, polls = 0
                f.answer = { operation, _, _ in
                    if operation == "search_server" || operation == "media_server" {
                        opens += 1
                        let handle = 100 + opens
                        if suspendOpen && opens == 1 { await gate.wait() }
                        return [media ? "visit" : "search": handle]
                    }
                    if operation.hasSuffix("_more") { return ["started": true] }
                    polls += 1
                    if !suspendOpen && polls == 1 { await gate.wait() }
                    return remote([["id": "latest", "thread": a.thread]])
                }
                let old = search.start(a, f.bridge(a))!
                try await until { gate.waiting }
                f.active = b
                let middle = search.start(b, f.bridge(b))!
                f.active = a
                let latest = search.start(a, f.bridge(a))!
                await Task.yield()
                try expect(opens == 1, "a replacement waits for stale native opens and polls to settle")
                gate.release()
                await old.value; await middle.value; await latest.value
                try expect(opens == 2 && f.peak == 1 && ids(search.rows) == ["latest"], "fast A/B/A changes have no overlapping native calls or stale rows")
                try expect(f.closed.count == 1 && f.closed[0].number == 101 && f.closed[0].scope == a, "a cancelled open/poll closes exactly its old handle with its captured scope")
                await search.clear().value
                try expect(f.closed.map(\.number) == [101, 102], "screen closure also releases the final resource")
            }
        }

        let scope = key(), f = Fixture(key()), search = SearchRemote(), gate = Gate()
        f.answer = { operation, _, _ in
            if operation == "search_server" { await gate.wait(); return ["search": 99] }
            throw Failure(description: "An old account must never be polled")
        }
        let old = search.start(scope, f.bridge(scope))!
        try await until { gate.waiting }
        f.active = key(generation: 3)
        let cleanup = search.clear()
        gate.release()
        await old.value; await cleanup.value
        try expect(f.calls.count == 1 && f.closed.count == 1 && f.closed[0].scope == scope, "switching accounts while a handle opens drops the answer and still cleans the old session")
    }

    private static func mediaPagination() async throws {
        for tab in 0...2 {
            let scope = key(query: "", thread: "generated-chat", tab: tab), f = Fixture(key(query: "", thread: "generated-chat", tab: tab))
            let saved = SearchPages(), server = SearchRemote()
            var pages = 0
            f.answer = { operation, fields, thread in
                try expect(thread == scope.thread, "all media calls preserve the original chat")
                switch operation {
                case "gallery":
                    try expect(fields["tab"] as? Int == tab && fields["limit"] as? Int == 60, "saved media uses the selected tab and gallery page size")
                    return ["rows": rows(0..<60)]
                case "media_server": return ["visit": 41]
                case "media_server_more":
                    try expect(fields["visit"] as? Int == 41 && fields["list"] as? Int == tab, "older media queues the right list on its visit")
                    return ["started": true]
                case "media_server_result":
                    pages += 1
                    return remote(rows(50..<(pages == 1 ? 80 : 100)), more: pages == 1)
                default: throw Failure(description: "Unexpected media operation")
                }
            }
            await saved.start(scope, f.bridge(scope), debounce: false).value
            try expect(saved.rows.count == 60 && SearchMedia.offersOlder(loaded: saved.loaded, failed: saved.failed, cursor: saved.cursor, encrypted: false), "a full saved gallery exposes its first older page")
            await server.start(scope, f.bridge(scope))?.value
            await server.next()?.value
            try expect(server.phase == .done && server.rows.count == 50 && !server.more, "older media pages use cumulative native results and reach the end")
            let localIDs = Set(ids(saved.rows))
            try expect(server.rows.filter { !localIDs.contains($0["id"] as? String ?? "") }.count == 40, "new older items can be presented without duplicating saved gallery entries")
            await server.clear().value
            try expect(f.closed.count == 1 && f.closed[0].operation == "media_server_close", "each media tab visit is released")
        }
    }

    private static func openingTargets() async throws {
        let scope = key(thread: "generated-chat"), f = Fixture(key(thread: "generated-chat")), opening = SearchOpening()
        var opened: [SearchTarget] = []
        f.online = false
        f.answer = { operation, fields, thread in
            if operation == "info" { return ["name": "Generated chat"] }
            try expect(operation == "from" && fields["message"] as? String == "generated-old", "opening an older saved hit reads its exact ID, never the newest page")
            return ["rows": [["id": "generated-old", "thread": thread]]]
        }
        let saved = SearchTarget(thread: scope.thread, message: "generated-old", query: scope.query, saved: true)
        await opening.start(saved, f.bridge(scope)) { target, row in if row != nil { opened.append(target) } }?.value
        try expect(opened == [saved] && !opening.busy && f.calls.map(\.operation) == ["info", "from"], "saved older hits open offline without fetching or losing their jump ID")

        f.online = true
        f.calls = []
        var reads = 0, polls = 0
        let gate = Gate()
        f.answer = { operation, fields, thread in
            if operation == "info" { await gate.wait(); return ["name": "Generated chat"] }
            try expect(fields["message"] as? String == "generated-server", "every history lookup retains the exact server hit ID")
            switch operation {
            case "from":
                reads += 1
                if reads == 1 { throw Failure(description: "No saved anchor") }
                return ["rows": [["id": "generated-server", "thread": thread]]]
            case "find": return ["state": 0]
            case "found": polls += 1; return ["state": polls == 1 ? 0 : 1]
            default: throw Failure(description: "Unexpected opening operation")
            }
        }
        let elsewhere = SearchTarget(thread: scope.thread, message: "generated-server", query: scope.query, saved: false)
        let task = opening.start(elsewhere, f.bridge(scope)) { target, row in if row != nil { opened.append(target) } }!
        try await until { gate.waiting }
        try expect(opening.busy && opening.start(elsewhere, f.bridge(scope), done: { _, _ in }) == nil, "duplicate taps cannot overlap message lookups")
        gate.release()
        await task.value
        try expect(opened == [saved, elsewhere] && !opening.busy, "a server-only hit becomes an exact navigation target once the native history lookup saves it")
        try expect(f.calls.map(\.operation) == ["info", "from", "find", "found", "found", "from"], "server hits follow the native find/found pipeline and verify the saved target")

        f.answer = { _, _, _ in ["name": "Generated chat"] }
        f.calls = []
        let chat = SearchTarget(thread: scope.thread, message: nil, query: "retained global query", saved: true)
        await opening.start(chat, f.bridge(scope)) { target, row in if row != nil { opened.append(target) } }?.value
        try expect(opened.last == chat && f.calls.map(\.operation) == ["info"], "global server chat hits carry their original query into conversation search")
    }

    private static func openingFailuresAndCancellation() async throws {
        let scope = key(thread: "generated-chat"), target = SearchTarget(thread: "generated-chat", message: "generated-server", query: "query", saved: false)
        let f = Fixture(scope), opening = SearchOpening()
        f.online = false
        try expect(opening.start(target, f.bridge(scope), done: { _, _ in }) == nil && f.calls.isEmpty, "offline unsaved hits are disabled before any native call")
        f.online = true
        var failed = 0
        for lookupState in [1, 2] {
            f.answer = { operation, _, thread in
                switch operation {
                case "info": return ["name": "Generated chat"]
                case "from": return ["rows": [["id": "wrong-message", "thread": thread]]]
                case "find": return ["state": lookupState]
                default: throw Failure(description: "A completed lookup must not poll")
                }
            }
            await opening.start(target, f.bridge(scope)) { _, row in if row == nil { failed += 1 } }?.value
            try expect(!opening.busy, "gone and mismatched lookup results release the disabled state")
        }
        try expect(failed == 2, "missing hits and falsely successful lookups cannot navigate to another message")

        f.calls = []
        f.answer = { operation, _, _ in operation == "info" ? ["name": "Generated encrypted chat", "encrypted": true] : ["rows": []] }
        let encrypted = SearchTarget(thread: scope.thread, message: "missing-local", query: "query", saved: true)
        await opening.start(encrypted, f.bridge(scope)) { _, row in if row == nil { failed += 1 } }?.value
        try expect(failed == 3 && f.calls.map(\.operation) == ["info", "from"], "missing encrypted hits remain local even when the account is online")

        let notStarted = Fixture(scope)
        let cancelled = opening.start(target, notStarted.bridge(scope), done: { _, _ in })!
        opening.clear()
        await cancelled.value
        try expect(notStarted.calls.isEmpty, "cancelling before the opening task starts makes no bridge call")

        for suspended in ["info", "from", "find", "found"] {
            let delayed = Fixture(scope), gate = Gate()
            var navigations = 0
            delayed.answer = { operation, _, _ in
                if operation == suspended { await gate.wait() }
                switch operation {
                case "info": return ["name": "Generated chat"]
                case "from": return ["rows": []]
                default: return ["state": 0]
                }
            }
            let task = opening.start(target, delayed.bridge(scope)) { _, _ in navigations += 1 }!
            try await until { gate.waiting }
            delayed.active = key(thread: scope.thread, generation: scope.generation + 1)
            opening.clear()
            gate.release()
            await task.value
            try expect(navigations == 0 && !opening.busy && delayed.calls.last?.operation == suspended, "account/query/screen cancellation after \(suspended) stops the next bridge call and stale navigation")
        }
    }
}
