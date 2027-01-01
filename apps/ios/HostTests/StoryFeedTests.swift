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
        try await gating()
        try await loadAndRead()
        try await ownChanges()
        try await failureAndCancellation()
        print("Stories feed: \(checks) production-controller regression checks passed")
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
        let cardCall = model.calls.first { $0.operation == "story_cards" }!
        try expect(cardCall.fields["people"] as? [String] == ["self", "friend"], "card reads contain only owners with something up")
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
}
