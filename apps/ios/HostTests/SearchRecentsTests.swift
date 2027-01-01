import Foundation

/// Production recent-destination storage, local resolution and opening with synthetic accounts only.
@main @MainActor enum SearchRecentsTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }

    private static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failed(description: "Line \(line): \(message)") }
    }

    private static func key(account: String = "generated-account", generation: Int = 1,
                            inbox: String = "/generated/inbox", session: Int? = 123, query: String = "") -> SearchKey {
        SearchKey(account: account, inbox: inbox, thread: "", query: query, generation: generation,
                  session: session, tab: nil, encrypted: false)
    }

    private static func info(_ name: String = "Generated chat", kind: Int = 1, folder: String = "inbox") -> [String: Any] {
        ["name": name, "kind": kind, "encrypted": kind == 15 || kind == 16, "folder": folder,
         "member": true, "listed": true, "blocked": false, "restricted": false]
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
        var active: SearchKey?
        var allowed = true
        var revision = 1
        var calls: [Call] = []
        var answer: (String) async throws -> [String: Any] = { _ in SearchRecentsTests.info() }

        init(_ key: SearchKey) { active = key }

        func bridge(_ scope: SearchKey, revision: Int? = nil) -> SearchBridge {
            SearchBridge(current: { self.allowed && self.active == scope && (revision == nil || self.revision == revision) },
                         online: { false }, ask: { operation, fields, thread in
                self.calls.append(Call(operation: operation, fields: fields, thread: thread))
                try SearchRecentsTests.expect(operation == "info" && fields.isEmpty, "recent resolution uses only the saved info operation")
                return try await self.answer(thread)
            }, close: { _, _, _ in
                preconditionFailure("Local recent destinations must not open server handles")
            }, debounce: {}, pause: {})
        }
    }

    private static func until(_ ready: () -> Bool, line: Int = #line) async throws {
        for _ in 0..<10_000 { if ready() { return }; await Task.yield() }
        throw Failed(description: "Line \(line): synthetic call did not reach its gate")
    }

    static func main() async throws {
        try history()
        try namesAndAccess()
        try await resolution()
        try await changedDestinations()
        try await ownershipAndLock()
        try await removalDuringResolution()
        try await directOpening()
        try await searchedOpening()
        try await cancelledOpening()
        print("Search recents: \(checks) synthetic regression checks passed")
    }

    private static func history() throws {
        try expect(SearchChatHistory.ids(nil).isEmpty, "old Keep files without chat history start empty")
        let many = (0..<18).map { "generated-\($0)" }
        let saved = ["", "\n", " ", many[0], many[0], "bad\nID", "bad\u{0}ID"] + many
        try expect(SearchChatHistory.ids(saved) == Array(many.prefix(10)), "history is deduplicated, validated and bounded to Android's ten IDs")
        try expect(SearchChatHistory.adding(many[5], to: saved) == [many[5]] + many.prefix(10).filter { $0 != many[5] }, "reopening an existing destination moves it to the front once")
        try expect(SearchChatHistory.adding("generated-new", to: many) == ["generated-new"] + Array(many.prefix(9)), "new destinations evict the oldest saved ID")
        try expect(SearchChatHistory.adding("", to: saved) == Array(many.prefix(10)), "an invalid open never consumes a slot")
        try expect(SearchChatHistory.ids([String(repeating: "x", count: 513), "Case", "case"]) == ["Case", "case"], "opaque IDs are bounded without case folding or rewriting")
        let removed = SearchChatHistory.removing(many[3], from: saved)
        try expect(!removed.contains(many[3]) && removed.count == 9, "individual removal drops that destination only")
        try expect(SearchChatHistory.removing("missing", from: many) == Array(many.prefix(10)), "removing a missing destination is harmless")
        try expect(SearchChatHistory.ids([]).isEmpty, "clearing destinations has an empty persisted representation")
        let data = try JSONEncoder().encode(SearchChatHistory.adding("101", to: ["102"]))
        try expect(String(decoding: data, as: UTF8.self) == "[\"101\",\"102\"]", "the persisted payload contains IDs only")

        let owner = key()
        let question = owner.savedChatInfo("101")
        try expect(question["account"] as? String == owner.account && question["inbox"] as? String == owner.inbox,
                   "local resolution explicitly scopes the original account and inbox")
        try expect(question["session"] as? Int == 0 && question["thread"] as? String == "101", "a live account's session is never used to resolve a destination")
        let ask = question["ask"] as? [String: Any]
        try expect(ask?.count == 1 && (ask?["info"] as? [String: Any])?.isEmpty == true, "resolving a name cannot search, send, mark read, accept or unblock")
    }

    private static func namesAndAccess() throws {
        for kind in [1, 2, 15, 16] {
            let chat = SearchRecentChat("generated", info: info("Current name", kind: kind))
            try expect(chat?.name == "Current name" && chat?.group == [2, 16].contains(kind)
                && chat?.encrypted == [15, 16].contains(kind), "plain and encrypted direct/group destinations retain their current route metadata")
        }
        try expect(SearchRecentChat("archived", info: info("Archive name", folder: "archived")) != nil, "a still-accessible archived destination remains usable")
        var renamed = info("Old thread title")
        renamed["peer"] = "other"
        renamed["members"] = [["id": "other", "name": "Current contact", "nickname": "Current nickname"],
                              ["id": "unrelated", "name": "Unrelated account name"]]
        renamed["body"] = "PRIVATE MESSAGE"
        try expect(SearchRecentChat("renamed", info: renamed)?.name == "Current nickname", "the current peer nickname wins over a stale thread name")
        renamed["members"] = [["id": "other", "name": "Current contact", "nickname": "  "]]
        try expect(SearchRecentChat("renamed", info: renamed)?.name == "Current contact", "blank nicknames fall back to the local contact")
        renamed["members"] = [["id": "unrelated", "name": "Unrelated account name"]]
        try expect(SearchRecentChat("renamed", info: renamed)?.name == "Old thread title", "an unrelated member's name cannot label the destination")
        try expect(SearchRecentChat("whitespace", info: info("  Name\nwith  spaces  "))?.name == "Name with spaces", "display labels normalize whitespace")
        for name in ["", "  \n ", "bad\u{0}name"] {
            try expect(SearchRecentChat("unnamed", info: info(name)) == nil, "missing and malformed names never fall back to the ID or a stored label")
        }
        for folder in ["hidden", "requests", "spam", "removed", "", "future-folder"] {
            try expect(SearchRecentChat("unavailable", info: info(folder: folder)) == nil, "held, removed and unknown folders are not suggested")
        }
        for field in ["blocked", "restricted"] {
            var unavailable = info()
            unavailable[field] = true
            try expect(SearchRecentChat("unavailable", info: unavailable) == nil, "\(field) destinations are not suggested")
        }
        for field in ["encrypted", "kind", "blocked", "restricted", "folder", "member", "listed"] {
            var malformed = info()
            malformed.removeValue(forKey: field)
            try expect(SearchRecentChat("malformed", info: malformed) == nil, "an incomplete info answer cannot assume \(field) access")
        }
        var departed = info(kind: 2)
        departed["member"] = false
        try expect(SearchRecentChat("departed", info: departed) == nil, "a group the account left is inaccessible")
        departed = info()
        departed["member"] = false
        try expect(SearchRecentChat("departed", info: departed) == nil, "removed membership is not bypassed for a listed direct chat")
        departed["listed"] = false
        try expect(SearchRecentChat("unlisted", info: departed) != nil, "a locally resolved unlisted direct chat can still be accessible")
        var unknown = info()
        unknown["kind"] = 9
        try expect(SearchRecentChat("unknown", info: unknown) == nil && SearchRecentChat("bad\nID", info: info()) == nil,
                   "unknown thread kinds and invalid identities are rejected")
    }

    private static func resolution() async throws {
        let owner = key(), fixture = Fixture(key()), recents = SearchRecents()
        let request = SearchRecents.Request(key: owner, chats: ["second", "first", "second", "missing", "blocked", "held"], revision: 1)
        fixture.answer = { id in
            switch id {
            case "missing": throw Failed(description: "Synthetic missing local chat")
            case "blocked": var row = info(); row["blocked"] = true; return row
            case "held": return info(folder: "requests")
            default: return info("Current \(id)")
            }
        }
        await recents.start(request, fixture.bridge(owner))?.value
        try expect(recents.shown(request).map(\.id) == ["second", "first"], "resolved names preserve recent order while skipping missing or inaccessible destinations")
        try expect(recents.shown(request).map(\.name) == ["Current second", "Current first"], "only current local chat names are published")
        try expect(fixture.calls.map(\.thread) == request.ids && !recents.busy, "each bounded ID is resolved once even when one lookup fails")
        try expect(recents.shown(nil).isEmpty, "non-search screens cannot see a cached recent name")
        let encoded = try JSONEncoder().encode(request.ids)
        try expect(!String(decoding: encoded, as: UTF8.self).contains("Current"), "resolved labels are separate from the saved IDs")

        let lots = SearchRecents.Request(key: owner, chats: (0..<50).map { "generated-\($0)" }, revision: 1)
        fixture.calls = []
        await recents.start(lots, fixture.bridge(owner))?.value
        try expect(fixture.calls.count == 10 && recents.shown(lots).count == 10, "imported oversized histories make at most ten local lookups")
        let empty = SearchRecents.Request(key: owner, chats: nil, revision: 1)
        fixture.calls = []
        await recents.start(empty, fixture.bridge(owner))?.value
        try expect(fixture.calls.isEmpty && recents.shown(empty).isEmpty && !recents.busy, "no saved IDs means no bridge work")
        fixture.active = key(query: "typed query")
        let typing = SearchRecents.Request(key: fixture.active!, chats: ["first"], revision: 1)
        try expect(recents.start(typing, fixture.bridge(typing.key)) == nil && fixture.calls.isEmpty, "recents are absent while a query is being typed")
    }

    private static func changedDestinations() async throws {
        let owner = key(), fixture = Fixture(key()), recents = SearchRecents()
        let first = SearchRecents.Request(key: owner, chats: ["chat"], revision: 1)
        fixture.answer = { _ in info("Name before sync") }
        await recents.start(first, fixture.bridge(owner, revision: 1))?.value
        try expect(recents.shown(first).first?.name == "Name before sync", "the first saved name is displayed")
        fixture.revision = 2
        let renamed = SearchRecents.Request(key: owner, chats: ["chat"], revision: 2)
        try expect(recents.shown(renamed).isEmpty && recents.shown(first).isEmpty, "a sync revision masks the old label before a replacement lookup finishes")
        fixture.answer = { _ in info("Renamed by current account") }
        await recents.start(renamed, fixture.bridge(owner, revision: 2))?.value
        try expect(recents.shown(renamed).first?.name == "Renamed by current account", "a rename is resolved afresh from local info")
        for folder in ["requests", "spam", "hidden"] {
            fixture.revision += 1
            let moved = SearchRecents.Request(key: owner, chats: ["chat"], revision: fixture.revision)
            fixture.answer = { _ in info("Do not show", folder: folder) }
            await recents.start(moved, fixture.bridge(owner, revision: fixture.revision))?.value
            try expect(recents.shown(moved).isEmpty, "moving a destination into \(folder) withdraws its name")
        }
    }

    private static func ownershipAndLock() async throws {
        let a = key(), b = key(account: "second-account", generation: 2, inbox: "/second/inbox")
        let recents = SearchRecents(), fixture = Fixture(a)
        let request = SearchRecents.Request(key: a, chats: ["shared-ID"], revision: 1)
        await recents.start(request, fixture.bridge(a))?.value
        fixture.allowed = false
        try expect(recents.shown(request).isEmpty, "locking masks resolved names synchronously")
        recents.clear()
        fixture.allowed = true
        try expect(recents.shown(request).isEmpty, "unlock cannot revive cleared names without local resolution")
        let gate = Gate()
        fixture.answer = { _ in await gate.wait(); return info("Private old-account name") }
        let old = recents.start(request, fixture.bridge(a))!
        try await until { gate.waiting }
        fixture.active = b
        let second = SearchRecents.Request(key: b, chats: ["shared-ID"], revision: 1)
        try expect(recents.shown(request).isEmpty && recents.shown(second).isEmpty, "an account boundary masks names even for colliding thread IDs")
        fixture.answer = { _ in info("Second account's current name") }
        await recents.start(second, fixture.bridge(b))?.value
        gate.release()
        await old.value
        try expect(recents.shown(second).first?.name == "Second account's current name", "a late first-account lookup cannot overwrite the selected account")
        for changed in [key(generation: 3), key(inbox: "/replaced/inbox"), key(session: 456)] {
            fixture.active = changed
            let current = SearchRecents.Request(key: changed, chats: ["shared-ID"], revision: 1)
            try expect(recents.shown(second).isEmpty && recents.shown(current).isEmpty, "generation, inbox and session changes immediately hide old names")
        }
        fixture.active = nil
        try expect(recents.shown(second).isEmpty && recents.start(second, fixture.bridge(b)) == nil, "sign-out has neither names nor local bridge requests")

        fixture.active = a
        let hidden = Gate()
        fixture.answer = { _ in await hidden.wait(); return info("Locked name") }
        let waiting = recents.start(request, fixture.bridge(a))!
        try await until { hidden.waiting }
        fixture.allowed = false
        recents.clear()
        hidden.release()
        await waiting.value
        fixture.allowed = true
        try expect(recents.shown(request).isEmpty && !recents.busy, "a locked in-flight read never republishes its label after unlock")
    }

    private static func removalDuringResolution() async throws {
        let owner = key(), fixture = Fixture(key()), recents = SearchRecents(), gate = Gate()
        let request = SearchRecents.Request(key: owner, chats: ["removed", "kept"], revision: 1)
        fixture.answer = { _ in await gate.wait(); return info("Removed name") }
        let old = recents.start(request, fixture.bridge(owner))!
        try await until { gate.waiting }
        let removed = SearchRecents.Request(key: owner, chats: ["kept"], revision: 1)
        fixture.answer = { _ in info("Kept name") }
        await recents.start(removed, fixture.bridge(owner))?.value
        gate.release()
        await old.value
        try expect(recents.shown(removed).map(\.id) == ["kept"] && recents.shown(request).isEmpty, "individual removal during resolution cannot be undone by a late lookup")
        try expect(fixture.calls.map(\.thread) == ["removed", "kept"], "a superseded read does not continue through the old ID list")
        let cleared = SearchRecents.Request(key: owner, chats: [], revision: 1)
        await recents.start(cleared, fixture.bridge(owner))?.value
        try expect(recents.shown(cleared).isEmpty && recents.shown(removed).isEmpty, "clear removes the displayed destinations immediately")
        let count = fixture.calls.count
        let cancelled = recents.start(request, fixture.bridge(owner))!
        recents.clear()
        await cancelled.value
        try expect(fixture.calls.count == count, "disappearing before the task starts prevents any local lookup")
    }

    private static func directOpening() async throws {
        let owner = key(), fixture = Fixture(key()), opening = SearchOpening()
        let target = SearchTarget(thread: "generated", message: nil, query: "", saved: true, destination: .recent)
        var history: [String]? = ["older"]
        var opened: [SearchTarget] = []
        let remember: (String) -> Void = { history = SearchChatHistory.adding($0, to: history) }
        let finish: (SearchTarget, [String: Any]?) -> Void = { target, row in
            if row != nil { opened.append(target) }
        }
        let gate = Gate()
        fixture.answer = { _ in await gate.wait(); return info("Resolved current name") }
        let work = opening.start(target, fixture.bridge(owner), remember: remember, done: finish)!
        try await until { gate.waiting }
        try expect(history == ["older"] && opened.isEmpty, "a pending tap does not enter history before a successful local open")
        try expect(opening.start(target, fixture.bridge(owner), remember: remember, done: finish) == nil, "duplicate recent taps have one active lookup")
        gate.release()
        await work.value
        try expect(opened == [target] && history == ["generated", "older"] && !opening.busy, "success records the direct chat once without retaining a query")
        try expect(fixture.calls.map(\.operation) == ["info"], "a recent chat opens offline without message/server work")
        for field in ["blocked", "restricted"] {
            fixture.answer = { _ in var row = info(); row[field] = true; return row }
            await opening.start(target, fixture.bridge(owner), remember: remember, done: finish)?.value
        }
        for folder in ["requests", "spam", "hidden"] {
            fixture.answer = { _ in info(folder: folder) }
            await opening.start(target, fixture.bridge(owner), remember: remember, done: finish)?.value
        }
        fixture.answer = { _ in throw Failed(description: "Gone since displayed") }
        await opening.start(target, fixture.bridge(owner), remember: remember, done: finish)?.value
        try expect(opened == [target] && history == ["generated", "older"] && !opening.busy, "removed, blocked, restricted and held destinations cannot open or reorder history after being displayed")
        let impossible = SearchTarget(thread: "generated", message: "message", query: "", saved: true, destination: .recent)
        try expect(opening.start(impossible, fixture.bridge(owner), remember: remember, done: finish) == nil, "direct destinations cannot turn into message lookups")
        fixture.calls = []
        let badID = SearchTarget(thread: "bad\nID", message: nil, query: "", saved: true, destination: .recent)
        try expect(opening.start(badID, fixture.bridge(owner), remember: remember, done: finish) == nil && fixture.calls.isEmpty, "invalid direct IDs are rejected before the bridge")
        let queried = SearchTarget(thread: "generated", message: nil, query: "typed words", saved: true)
        try expect(!queried.direct && queried.query == "typed words", "server chat hits preserve the old conversation-search route")
        let filtered = SearchTarget(thread: "blocked-chat", message: nil, query: "typed words", saved: true, destination: .chat)
        fixture.answer = { _ in var row = info(); row["blocked"] = true; return row }
        await opening.start(filtered, fixture.bridge(owner), remember: remember, done: finish)?.value
        try expect(opened.last == filtered && history == ["generated", "older"], "an explicit filtered-chat open keeps its existing read-only access without adding an inaccessible recent suggestion")
    }

    private static func searchedOpening() async throws {
        let opening = SearchOpening(), gate = Gate()
        let target = SearchTarget(thread: "generated", message: "matched-message", query: "typed words", saved: true)
        var remembered: [String] = [], opened: [SearchTarget] = [], calls: [String] = []
        var found = false
        let bridge = SearchBridge(current: { true }, online: { false }, ask: { operation, _, thread in
            calls.append(operation)
            if operation == "info" { return info("Current message chat") }
            try expect(operation == "from", "a saved message hit stays local")
            await gate.wait()
            return ["rows": found ? [["thread": thread, "id": "matched-message"]] : []]
        }, close: { _, _, _ in }, pause: {})
        let remember: (String) -> Void = { remembered.append($0) }
        let done: (SearchTarget, [String: Any]?) -> Void = { target, row in if row != nil { opened.append(target) } }
        let work = opening.start(target, bridge, remember: remember, done: done)!
        try await until { gate.waiting }
        try expect(remembered.isEmpty, "info success alone does not remember a message whose anchor has not resolved")
        gate.release()
        await work.value
        try expect(remembered.isEmpty && opened.isEmpty, "a failed saved message anchor does not add its chat")
        gate.waiting = false
        found = true
        let succeeded = opening.start(target, bridge, remember: remember, done: done)!
        try await until { gate.waiting }
        gate.release()
        await succeeded.value
        try expect(remembered == [target.thread] && opened == [target], "a successful saved-message open remembers its containing chat exactly once")
        try expect(calls == ["info", "from", "info", "from"], "remembering never adds a send or server lookup")
        let chat = SearchTarget(thread: "generated", message: nil, query: "retained global query", saved: true)
        await opening.start(chat, bridge, remember: remember, done: done)?.value
        try expect(opened.last == chat && remembered == [target.thread, chat.thread], "global server-chat results also remember their destination while preserving the query")
    }

    private static func cancelledOpening() async throws {
        for change in ["account", "round-trip", "lock", "query", "disappear"] {
            let owner = key(), fixture = Fixture(key()), opening = SearchOpening(), gate = Gate()
            var navigations = 0, remembers = 0
            fixture.answer = { _ in await gate.wait(); return info("Late name") }
            let target = SearchTarget(thread: "generated", message: nil, query: "", saved: true, destination: .recent)
            let work = opening.start(target, fixture.bridge(owner), remember: { _ in remembers += 1 }) { _, _ in
                navigations += 1
            }!
            try await until { gate.waiting }
            if change == "account" { fixture.active = key(account: "second-account", generation: 2) }
            else if change == "round-trip" { fixture.active = key(generation: 3) }
            else if change == "lock" { fixture.allowed = false }
            else if change == "query" { fixture.active = key(query: "new query") }
            opening.clear()
            gate.release()
            await work.value
            try expect(navigations == 0 && remembers == 0 && !opening.busy, "\(change) cancels late navigation and history writes")
        }
    }
}
