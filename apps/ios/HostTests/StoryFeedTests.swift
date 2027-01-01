import Foundation

// Only Apple observation, app state, the surrounding model and file holder are replaced.
// StoryTests.sh compiles the actual StoryFeed controller directly from the production file.
@propertyWrapper struct Published<Value> { var wrappedValue: Value }
protocol ObservableObject: AnyObject {}

@MainActor final class UIApplication {
    enum State { case active, background }
    static let shared = UIApplication()
    var applicationState = State.active
}

@MainActor enum Choice {
    static let receipts = "share_activity"
    static var values: [String: Bool] = [:]
    static func on(_ key: String, or standard: Bool = false) -> Bool { values[key] ?? standard }
}

@MainActor final class StoryFiles {
    static var closures = 0
    func close() { Self.closures += 1 }
}

@MainActor final class Model {
    struct Call { let operation: String; let fields: [String: Any?]; let thread: String; let session: Int? }
    enum Failure: Error { case unavailable }
    var account: String? = "self"
    var activitySharing: Bool { Choice.on(Choice.receipts) }
    var session: Int? = 17
    var name = "Synthetic Self"
    var online = true, hidden = false, sparing = false
    var calls: [Call] = []
    var handler: ((String, [String: Any?], String) async throws -> [String: Any])?

    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> [String: Any] {
        calls.append(Call(operation: operation, fields: fields, thread: thread, session: session))
        guard let handler else { throw Failure.unavailable }
        return try await handler(operation, fields, thread)
    }
}

@main struct StoryFeedTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }

    private static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failed(description: "Line \(line): \(message)") }
    }

    private static func card(_ person: String, _ story: String, kind: String = "photo") -> String {
        [person, story, "1800000000", "0", "1", kind, "", "", "", kind == "note" ? "Synthetic note" : ""].joined(separator: "\t")
    }

    @MainActor static func main() async throws {
        try avatarActions()
        try await gating()
        try await loadAndRead()
        try await ownChanges()
        try await failureAndCancellation()
        try await partialFailuresAndRetry()
        try await forcedRefreshWhileBusy()
        try await slowOwnDoesNotBlockFriends()
        try await concurrentCards()
        try await cardLimitWithOwn()
        try await ownUpdateWins()
        print("Stories feed: \(checks) production-controller regression checks passed")
    }

    private static func avatarActions() throws {
        let photo = StoryCard(card("self", "own-photo"))!
        let note = StoryCard(card("self", "own-note", kind: "note"))!
        var own = StoryPerson(id: "self", name: "You", up: false, seenFirst: true, own: true, cards: [])
        try expect(StoryAvatarAction(own, hasContact: false) == .addPhoto, "an empty own avatar opens the photo composer directly")
        own.cards = [note]
        try expect(StoryAvatarAction(own, hasContact: false) == .addPhoto, "an own note stays on its bubble and does not change the add-story avatar")
        own.cards = [note, photo]
        try expect(StoryAvatarAction(own, hasContact: false) == .story, "an existing own story opens directly from its avatar")
        own.cards = []
        try expect(StoryAvatarAction(own, hasContact: false, storiesUnavailable: true) == .story, "an unavailable own story retries its read rather than assuming no story")
        var friend = StoryPerson(id: "friend", name: "Friend", up: true, seenFirst: false)
        try expect(StoryAvatarAction(friend, hasContact: true) == .story, "an unloaded story ring reads stories before falling back to a chat shortcut")
        friend.cards = [StoryCard(card("friend", "friend-note", kind: "note"))!]
        try expect(StoryAvatarAction(friend, hasContact: true) == .chat, "a note-only contact has one note route and keeps its avatar chat shortcut")
        try expect(StoryAvatarAction(friend, hasContact: false) == .profile, "a note-only avatar without a chat opens the profile")
        try expect(StoryAvatarAction(friend, hasContact: true, storiesUnavailable: true) == .story, "a failed story bucket remains retryable even when a note loaded")
        friend.cards?.append(StoryCard(card("friend", "friend-photo"))!)
        try expect(StoryAvatarAction(friend, hasContact: true) == .story, "a contact with a story opens that story from the ring")
    }

    @MainActor private static func ownChanges() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        fixture(model)
        await feed.refresh(model)
        let friend = feed.people.first { $0.id == "friend" }!
        model.calls = []
        model.handler = { operation, fields, _ in
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t1\t0"]] }
            if operation == "story_cards", fields["people"] as? [String] == ["self"] { return ["lines": [card("self", "new-own-photo")]] }
            throw Model.Failure.unavailable
        }
        await feed.refreshOwn(model)
        try expect(feed.people.first?.stories.first?.id == "new-own-photo", "a confirmed or uncertain post can refresh the actual own bucket")
        try expect(feed.people.first(where: { $0.id == "friend" }) == friend, "own-post settlement leaves other people's cards intact")
        try expect(model.calls.map(\.operation) == ["story_own", "story_cards"], "post settlement repeats only own reads and never the mutation or the tray")
        model.calls = []
        model.handler = { operation, _, _ in
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t0\t1"]] }
            throw Model.Failure.unavailable
        }
        await feed.refreshOwn(model)
        try expect(feed.people.first?.stories.isEmpty == true && feed.people.first?.ring == false, "a settled deletion clears the own story ring")
        try expect(model.calls.count == 1, "an empty own bucket does not request cards")
        Choice.values["stories"] = false
        await feed.refreshOwn(model)
        try expect(model.calls.count == 1, "turning the experiment off stops mutation follow-up reads")
    }

    @MainActor private static func gating() async throws {
        let model = Model(), feed = StoryFeed()
        Choice.values = [:]
        await feed.refresh(model, force: true)
        try expect(model.calls.isEmpty && feed.people.isEmpty, "default-off Stories performs no bridge call")
        Choice.values["stories"] = true
        for blocked in 0..<4 {
            model.online = true; model.hidden = false; model.session = 17; UIApplication.shared.applicationState = .active
            switch blocked {
            case 0: model.online = false
            case 1: model.hidden = true
            case 2: model.session = nil
            default: UIApplication.shared.applicationState = .background
            }
            await feed.refresh(model, force: true)
            try expect(model.calls.isEmpty, "offline, locked, sessionless and background trays stay quiet (\(blocked))")
        }
        UIApplication.shared.applicationState = .active
    }

    @MainActor private static func fixture(_ model: Model) {
        model.handler = { operation, _, _ in
            switch operation {
            case "story_tray": return ["lines": ["friend\tSynthetic Friend\t1\t0", "empty\tNo story\t0\t1"]]
            case "story_own": return ["lines": ["self\tSynthetic Self\t1\t0"]]
            case "story_cards": return ["lines": [card("self", "own-photo"), card("friend", "friend-note", kind: "note"), card("friend", "friend-photo")]]
            case "activity": return [:]
            case "story_seen": return ["told": true]
            default: throw Model.Failure.unavailable
            }
        }
    }

    @MainActor private static func loadAndRead() async throws {
        Choice.values = ["stories": true, Choice.receipts: false]
        let model = Model(), feed = StoryFeed()
        fixture(model)
        await feed.refresh(model)
        try expect(feed.people.map(\.id) == ["self", "friend", "empty"], "real loader inserts the own row before the server's people")
        try expect(feed.people[1].note?.text == "Synthetic note" && feed.people[1].stories.first?.id == "friend-photo", "real loader supplies both the note handoff and story cards")
        try expect(feed.people[2].cards == [] && !feed.loading && feed.problem.isEmpty, "successful completion settles the tray and empty owners")
        let owners = model.calls.filter { $0.operation == "story_cards" }.flatMap { $0.fields["people"] as? [String] ?? [] }
        try expect(Set(owners) == ["self", "friend"] && owners.count == 2, "card reads contain only owners with something up")
        try expect(!model.calls.contains { ["story_file", "story_face", "story_seen"].contains($0.operation) }, "loading a tray neither prefetches story media nor sends receipts")
        let count = model.calls.count
        await feed.refresh(model)
        try expect(model.calls.count == count, "the fresh tray is reused until its due time")
        let friend = feed.people[1].stories[0]
        await feed.viewed(friend, own: false, model: model)
        try expect(!feed.people[1].unseen && model.calls.count == count, "receipts-off playback updates the ring locally without a request")
        Choice.values[Choice.receipts] = true
        await feed.viewed(friend, own: false, model: model)
        await feed.viewed(friend, own: false, model: model)
        try expect(model.calls.filter { $0.operation == "story_seen" }.count == 1, "the real feed sends at most one receipt per story")
        try expect(model.calls.suffix(2).map(\.operation) == ["activity", "story_seen"], "the current receipt preference reaches Rust before a viewed receipt")
        let after = model.calls.count
        await feed.viewed(feed.people[0].stories[0], own: true, model: model)
        try expect(model.calls.count == after, "the real feed never tells an owner about their own story")
        await feed.refresh(model, force: true)
        try expect(!feed.people[1].unseen, "locally viewed rings survive a refresh even if Rust still reports unseen")
    }

    @MainActor private static func failureAndCancellation() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        fixture(model)
        await feed.refresh(model)
        let held = feed.people
        model.handler = { _, _, _ in throw Model.Failure.unavailable }
        await feed.refresh(model, force: true)
        try expect(feed.people == held && !feed.loading && !feed.problem.isEmpty, "failed network reads preserve the displayed tray and expose a retry message")
        let failedCount = model.calls.count
        await feed.refresh(model)
        try expect(model.calls.count == failedCount, "failure waits for the retry interval instead of looping")
        var pending: CheckedContinuation<Void, Never>?
        model.handler = { operation, _, _ in
            if operation == "story_tray" {
                await withCheckedContinuation { pending = $0 }
                return ["lines": ["old-account-person\tOld response\t1\t0"]]
            }
            if operation == "story_own" { return ["lines": ["self\tOld self\t0\t1"]] }
            throw Model.Failure.unavailable
        }
        let old = Task { @MainActor in await feed.refresh(model, force: true) }
        for _ in 0..<100 where pending == nil { await Task.yield() }
        try expect(pending != nil && feed.loading, "test has a real production load suspended in its transport")
        feed.cancel()
        model.account = "other"; model.session = 18
        model.handler = { operation, _, _ in
            if operation == "story_tray" { return ["lines": [String]()] }
            if operation == "story_own" { return ["lines": ["other\tOther self\t0\t1"]] }
            throw Model.Failure.unavailable
        }
        await feed.refresh(model, force: true)
        pending?.resume()
        await old.value
        try expect(feed.people.map(\.id) == ["other"] && feed.people.first?.name == "Other self", "a late response cannot replace the next account's tray")
        try expect(!feed.loading && StoryFiles.closures >= 2, "account changes invalidate the old load and old file holder")
        let count = model.calls.count
        await feed.viewed(held[1].stories[0], own: false, model: model)
        try expect(model.calls.count == count, "a previous account's displayed story cannot send a receipt through the new session")
    }

    @MainActor private static func partialFailuresAndRetry() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        fixture(model)
        await feed.refresh(model)
        model.handler = { operation, _, _ in
            switch operation {
            case "story_tray": return ["lines": ["friend\tSynthetic Friend\t1\t0"]]
            case "story_own": return ["lines": [String]()]
            case "story_cards": return ["lines": [card("friend", "new-friend-note", kind: "note")]]
            default: throw Model.Failure.unavailable
            }
        }
        await feed.refresh(model, force: true)
        try expect(feed.problem == "Your notes and stories couldn’t load." && feed.people[1].note?.id == "new-friend-note", "an empty own response is a visible failure even when friends load successfully")
        try expect(feed.people[0].stories.first?.id == "own-photo", "failed own listing preserves the last own cards")
        model.handler = { operation, _, _ in
            switch operation {
            case "story_tray": return ["lines": ["friend\tSynthetic Friend\t1\t0"]]
            case "story_own": return ["lines": ["self\tSynthetic Self\t1\t0"], "notes_loaded": false, "stories_loaded": true]
            case "story_cards": return ["lines": [card("self", "updated-own-photo"), card("friend", "friend-note", kind: "note")]]
            default: throw Model.Failure.unavailable
            }
        }
        await feed.refresh(model, force: true)
        try expect(feed.problem == "Some notes couldn’t load." && feed.problems.notes == ["self"], "a failed separate own-note lookup survives successful cards and names notes")
        try expect(feed.people[0].stories.first?.id == "updated-own-photo", "an own-note failure still allows the newly fetched photo")
        let playable = await feed.cards(for: "self", model: model)
        try expect(playable?.stories.first?.id == "updated-own-photo" && feed.problem == "Some notes couldn’t load.", "a notes-only failure stays visible while the successfully loaded own story can open")
        let held = feed.people
        model.handler = { operation, _, _ in
            if operation == "story_tray" { return ["lines": ["friend\tSynthetic Friend\t1\t0"]] }
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t1\t0"]] }
            return ["lines": ["malformed card"]]
        }
        await feed.refresh(model, force: true)
        try expect(feed.people == held && feed.problem == "Some notes and stories couldn’t load.", "malformed card responses cannot clear existing words or photos as if empty")
        model.calls = []
        model.handler = { operation, fields, _ in
            if operation == "story_cards", fields["people"] as? [String] == ["friend"] {
                return ["lines": [card("friend", "retried-note", kind: "note")]]
            }
            throw Model.Failure.unavailable
        }
        let opened = await feed.cards(for: "friend", model: model)
        try expect(opened?.note?.id == "retried-note" && !feed.problems.people.contains("friend"), "tapping an owner retries failed cards even when stale cards are already present")
        try expect(model.calls.map(\.operation) == ["story_cards"], "an individual retry repeats only that owner’s read")
        model.handler = { operation, _, _ in
            if operation == "story_own" { return ["lines": ["self\tMe\t1\t1"]] }
            if operation == "story_cards" { return ["lines": [card("self", "mine", kind: "note")], "missing_buckets": ["self"]] }
            throw Model.Failure.unavailable
        }
        await feed.refresh(model, force: true)
        try expect(feed.people[0].note?.id == "mine" && feed.problems.stories.contains("self"), "an unavailable story bucket preserves the separate note")
        model.calls = []
        fixture(model)
        await feed.refresh(model, force: true)
        try expect(model.calls.contains { $0.operation == "story_tray" && $0.fields["retry"] as? Bool == true }, "explicit retry bypasses a cached tray failure")
        try expect(feed.problem.isEmpty && feed.settled, "a complete successful refresh clears all previous read failures")
        model.calls = []
        feed.cancel()
        await feed.refresh(model)
        try expect(model.calls.isEmpty, "returning to an already settled tray preserves the ten-minute read cadence")
        var pending: CheckedContinuation<Void, Never>?
        model.handler = { operation, _, _ in
            if operation == "story_tray" {
                await withCheckedContinuation { pending = $0 }
                return ["lines": [String]()]
            }
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t0\t1"]] }
            throw Model.Failure.unavailable
        }
        let interrupted = Task { @MainActor in await feed.refresh(model, force: true) }
        for _ in 0..<1000 where pending == nil { await Task.yield() }
        try expect(pending != nil, "a manual reload of the previously fresh tray is in flight")
        feed.cancel(); model.calls = []
        fixture(model)
        await feed.refresh(model)
        pending?.resume()
        await interrupted.value
        try expect(!model.calls.isEmpty && feed.people.contains(where: { $0.id == "friend" }), "resuming an interrupted reload does not wait behind the old freshness deadline or accept its late response")
        model.online = false; model.account = "next-account"; model.session = nil
        feed.synchronize(model)
        try expect(feed.people.isEmpty && !feed.settled && feed.matches(model), "a disconnected account switch immediately removes the old account’s notes")
    }

    @MainActor private static func forcedRefreshWhileBusy() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        var pending: CheckedContinuation<Void, Never>?
        var listings = 0
        model.handler = { operation, _, _ in
            if operation == "story_tray" {
                listings += 1
                if listings == 1 { await withCheckedContinuation { pending = $0 } }
                return ["lines": [String]()]
            }
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t0\t1"]] }
            throw Model.Failure.unavailable
        }
        let loading = Task { @MainActor in await feed.refresh(model) }
        for _ in 0..<1000 where pending == nil { await Task.yield() }
        try expect(pending != nil && feed.loading, "the first tray request is suspended")
        await feed.refresh(model, force: true)
        await feed.refresh(model, force: true)
        pending?.resume()
        await loading.value
        try expect(listings == 2 && !feed.loading && feed.settled, "manual retries during a load coalesce into one real follow-up instead of being dropped")
        try expect(model.calls.filter { $0.operation == "story_own" }.count == 2, "a coalesced retry refreshes the own-note lookup too")
    }

    @MainActor private static func concurrentCards() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        var pending: CheckedContinuation<Void, Never>?
        var active = 0, most = 0
        model.handler = { operation, fields, _ in
            if operation == "story_tray" { return ["lines": (0..<11).map { "p-\($0)\tPerson \($0)\t1\t0" }] }
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t0\t1"]] }
            guard operation == "story_cards", let ids = fields["people"] as? [String] else { throw Model.Failure.unavailable }
            active += 1; most = max(most, active)
            defer { active -= 1 }
            if ids.first == "p-0" { await withCheckedContinuation { pending = $0 } }
            else { await Task.yield() }
            return ["lines": ids.map { card($0, "note-" + $0, kind: "note") }]
        }
        let loading = Task { @MainActor in await feed.refresh(model) }
        for _ in 0..<2000 where feed.people.first(where: { $0.id == "p-10" })?.note == nil { await Task.yield() }
        let following = feed.people.first(where: { $0.id == "p-10" })?.note
        pending?.resume()
        await loading.value
        try expect(pending != nil && following != nil, "later owners become readable while the first card group is still suspended")
        try expect(most == 2, "the tray uses at most Android’s two background card lanes")
        let groups = model.calls.filter { $0.operation == "story_cards" }.compactMap { $0.fields["people"] as? [String] }
        try expect(groups.count == 3 && groups.allSatisfy { $0.count <= 5 }, "parallel loading preserves Rust’s five-owner request limit")
        try expect(feed.people.filter { $0.note != nil }.count == 11 && feed.problem.isEmpty, "every successful lane contributes its actual note contents")
    }

    @MainActor private static func slowOwnDoesNotBlockFriends() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        var pending: CheckedContinuation<Void, Never>?
        model.handler = { operation, _, _ in
            if operation == "story_tray" { return ["lines": ["friend\tSynthetic Friend\t1\t0"]] }
            if operation == "story_own" {
                await withCheckedContinuation { pending = $0 }
                throw Model.Failure.unavailable
            }
            if operation == "story_cards" { return ["lines": [card("friend", "early-friend-note", kind: "note"), card("friend", "early-friend-photo")]] }
            throw Model.Failure.unavailable
        }
        let loading = Task { @MainActor in await feed.refresh(model) }
        for _ in 0..<2000 where feed.people.first(where: { $0.id == "friend" })?.note == nil { await Task.yield() }
        let early = feed.people.first(where: { $0.id == "friend" })
        pending?.resume()
        await loading.value
        try expect(pending != nil && early?.note?.id == "early-friend-note" && early?.stories.first?.id == "early-friend-photo", "friends' actual notes and stories load while the separate own lookup is still suspended")
        try expect(feed.problem == "Your notes and stories couldn’t load." && feed.people.contains(where: \.own), "the late own failure exposes its warning and a compose row without losing friends")
    }

    @MainActor private static func cardLimitWithOwn() async throws {
        Choice.values = ["stories": true]
        for hasOwn in [false, true] {
            let model = Model(), feed = StoryFeed()
            model.handler = { operation, fields, _ in
                if operation == "story_tray" { return ["lines": (0..<52).map { "p-\($0)\tPerson \($0)\t1\t0" }] }
                if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t\(hasOwn ? 1 : 0)\t1"]] }
                guard operation == "story_cards", let ids = fields["people"] as? [String] else { throw Model.Failure.unavailable }
                return ["lines": ids.map { card($0, "photo-" + $0) }]
            }
            await feed.refresh(model)
            let groups = model.calls.filter { $0.operation == "story_cards" }.compactMap { $0.fields["people"] as? [String] }
            let owners = groups.flatMap { $0 }
            try expect(owners.count == 40 && Set(owners).count == 40 && groups.allSatisfy { $0.count <= 5 }, "the complete pipeline caps reads at forty unique owners, with own up=\(hasOwn)")
            try expect(owners.contains("self") == hasOwn, "the own owner gets its reserved slot only when something is up")
        }
    }

    @MainActor private static func ownUpdateWins() async throws {
        Choice.values = ["stories": true]
        let model = Model(), feed = StoryFeed()
        var pending: CheckedContinuation<Void, Never>?
        var ownReads = 0
        model.handler = { operation, fields, _ in
            if operation == "story_tray" { return ["lines": ["friend\tSynthetic Friend\t1\t0"]] }
            if operation == "story_own" { return ["lines": ["self\tSynthetic Self\t1\t0"]] }
            guard operation == "story_cards", let ids = fields["people"] as? [String] else { throw Model.Failure.unavailable }
            guard ids.contains("self") else { return ["lines": ids.map { card($0, "before-" + $0, kind: "note") }] }
            ownReads += 1
            if ownReads == 1 {
                await withCheckedContinuation { pending = $0 }
                return ["lines": ids.map { card($0, "before-" + $0, kind: "note") }]
            }
            return ["lines": [card("self", "after-own-change", kind: "note")]]
        }
        let loading = Task { @MainActor in await feed.refresh(model) }
        for _ in 0..<1000 where pending == nil { await Task.yield() }
        await feed.refreshOwn(model)
        try expect(feed.people.first?.note?.id == "after-own-change", "own change can settle while the initial tray is still fetching cards")
        pending?.resume()
        await loading.value
        try expect(feed.people.first?.note?.id == "after-own-change", "the older row response cannot overwrite a newly settled own note")
        try expect(feed.people.first(where: { $0.id == "friend" })?.note?.id == "before-friend", "the unaffected peer cards from the older row still arrive")
    }
}
