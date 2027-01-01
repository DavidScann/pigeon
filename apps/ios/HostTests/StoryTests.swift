import Foundation

/// Exercises production Stories logic using synthetic bridge rows and a recording transport.
@main struct StoryTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private enum TransportFailure: Error { case disconnected }

    private static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failed(description: "Line \(line): \(message)") }
    }

    private static func line(_ person: String = "friend", _ id: String = "c3Rvcnk=", kind: String = "photo", seen: Bool = false, answer: Bool = true, text: String = "", title: String = "", artist: String = "", from: String = "") -> String {
        [person, id, "1800000000", seen ? "1" : "0", answer ? "1" : "0", kind, title, artist, from, text].joined(separator: "\t")
    }

    static func main() async throws {
        try parsing()
        try fillingAndLimits()
        try partialReads()
        try contactsBeforeNotes()
        try navigation()
        try receipts()
        try timingAndGeometry()
        try audiencesAndOutcomes()
        try commands()
        try await transport()
        print("Stories: \(checks) synthetic regression checks passed")
    }

    private static func contactsBeforeNotes() throws {
        struct Contact: Identifiable { let id: String }
        let contacts = ["7", "12", "14"].map(Contact.init)
        let people = StoryLines.people(["self\tMe\t0\t1", "7\tMaya\t1\t0", "9\tAlex\t1\t0", "12\tSofia\t1\t0"], account: "self")
        let before = StoryTile.row([people[0]], contacts: contacts)
        let loaded = StoryTile.row(people, contacts: contacts)
        try expect(before.map(\.id) == [.updates("self"), .shortcut("7"), .shortcut("12"), .shortcut("14")], "presence can arrive first")
        try expect(loaded.map(\.id) == [.updates("self"), .updates("7"), .updates("9"), .updates("12"), .shortcut("14")], "notes replace shortcuts and keep unrelated people")
        try expect(before[1].id != loaded[1].id && before[2].id != loaded[3].id, "transition to a note replaces the entire chat-only tile")
        guard case .updates(let person, let contact) = loaded[1] else { throw Failed(description: "missing update") }
        try expect(person.id == "7" && contact?.id == person.id, "note tile retains the correct activity badge")
        try expect(StoryTile.row(people, contacts: contacts + contacts).count == loaded.count, "duplicate contacts never duplicate tiles")
    }

    private static func parsing() throws {
        let card = StoryCard(line())!
        try expect(card.id == "c3Rvcnk=" && card.person == "friend", "opaque story and owner IDs are preserved exactly")
        try expect(card.kind == .photo && card.answer && !card.seen, "photo kind and flags come from Rust")
        try expect(card.at == Date(timeIntervalSince1970: 1_800_000_000), "story timestamps are seconds rather than message milliseconds")
        try expect(StoryCard(line(), opened: [card.id])?.seen == true, "local opened IDs preserve unread state without receipts")
        let words = "One\tpart\nAnother part 🐦"
        let note = StoryCard(line(kind: "note", text: words, title: "Synthetic tune", artist: "Synthetic artist", from: "1500"))!
        try expect(note.parts.count == 10 && note.parts[9] == words, "the final note field preserves embedded tabs and newlines")
        try expect(StoryCard(line(kind: "video"))?.kind == .video, "video cards remain videos")
        for malformed in ["", "owner\tmissing", line(kind: "future"), line(""), line("friend", ""),
                          line(from: "bad"), line(from: "-1"), line().replacingOccurrences(of: "1800000000", with: "NaN"),
                          line().replacingOccurrences(of: "1800000000", with: "-1"),
                          line().replacingOccurrences(of: "1800000000", with: String(Int64.max))] {
            try expect(StoryCard(malformed) == nil, "malformed card cannot reach playback: \(malformed.prefix(30))")
        }
        let people = StoryLines.people(["self\tMe\t1\t0", "friend\tFriend\t1\t1", "empty\t\t0\t0",
            "friend\tDuplicate\t1\t0", "\tNo ID\t1\t0", "bad\tBad\t2\t0", "bad\tBad\t1\t0\textra"], account: "self")
        try expect(people.count == 3 && people.first?.own == true && people[1].own == false, "deduplicated tray derives ownership from the account ID")
        try expect(people[2].name == "Messenger user", "a missing name has a readable fallback")
        try expect(people[1].ring && !people[1].unseen && people[1].cards == nil, "tray flags apply until cards arrive")
        let entry = NoteEntry(person: "friend", name: "Synthetic Friend", own: false, parts: note.parts, thread: "encrypted-route")
        try expect(entry.id == note.id && entry.storyID == note.id && entry.person == "friend", "note handoff retains both Rust identifiers")
        try expect(entry.text == words && entry.title == "Synthetic tune" && entry.artist == "Synthetic artist" && entry.from == 1500, "raw note and song metadata survive the handoff")
        try expect(entry.name == "Synthetic Friend" && entry.thread == "encrypted-route" && entry.answer && !entry.own, "note handoff includes author, reply permission and resolved route")
        try expect(entry.words.contains(words) && entry.words.contains("♪ Synthetic tune"), "tray note preview includes text and song title without playing anything")
        let broken = NoteEntry(person: "friend", name: "Friend", own: false, parts: [])
        try expect(broken.storyID.isEmpty && broken.text.isEmpty && !broken.answer && broken.from == nil, "an incomplete note entry is harmless to the separate note adapter")
    }

    private static func fillingAndLimits() throws {
        var people = StoryLines.people(["a\tAlice\t1\t0", "b\tBob\t1\t0", "c\tCasey\t1\t0"], account: "self")
        StoryLines.fill(&people, asked: ["a", "b"], lines: [line("a", "photo-a"), line("a", "photo-a"),
            line("a", "note-a", kind: "note", text: "Hello"), line("b", "video-b", kind: "video"),
            line("c", "outside-request"), "bad"], opened: ["photo-a"])
        try expect(people[0].cards?.count == 2 && people[0].stories.count == 1, "duplicate cards are ignored and notes do not become story pages")
        try expect(people[0].note?.text == "Hello" && !people[0].unseen, "notes and local read rings project independently")
        try expect(people[1].stories.first?.kind == .video && people[2].cards == nil, "only the owners requested receive cards")
        StoryLines.fill(&people, asked: ["b"], lines: [], opened: [])
        try expect(people[1].cards == [] && !people[1].ring && people[0].cards?.count == 2, "a successful empty response clears that owner while preserving others")
        let many = StoryLines.people((0..<47).map { "person-\($0)\tPerson \($0)\t1\t0" } + ["not-up\tNo cards\t0\t0"], account: "self")
        let groups = StoryLines.groups(many)
        try expect(groups.count == 8 && groups.allSatisfy { $0.count == 5 }, "the tray never exceeds forty owners or Rust's five-owner request limit")
        try expect(groups.flatMap { $0 } == many.prefix(40).map(\.id), "batching preserves the server's person order")
        try expect(StoryLines.groups([]).isEmpty, "empty trays produce no card request")
        try expect(StoryLines.groups([StoryPerson(id: "empty", name: "Nobody", up: false, seenFirst: false)]).isEmpty, "owners with nothing up are never requested")
    }

    private static func navigation() throws {
        var people = StoryLines.people(["a\tAlice\t1\t0", "note\tNote only\t1\t0", "b\tBob\t1\t0"], account: "self")
        StoryLines.fill(&people, asked: people.map(\.id), lines: [line("a", "a-seen", seen: true), line("a", "a-new"),
            line("note", "a-note", kind: "note", text: "Not a story"), line("b", "b-seen", seen: true), line("b", "b-new")], opened: [])
        var cursor = StoryCursor(people: people, start: "a")!
        try expect(cursor.shown.id == "a-new" && cursor.card == 1, "viewing starts at the selected owner's first unread story")
        try expect(cursor.move(-1) && cursor.shown.id == "a-seen", "a left tap goes back within an owner")
        try expect(cursor.move(-1) && cursor.shown.id == "a-seen", "a left tap at the beginning stays at the first story")
        try expect(cursor.move(1) && cursor.shown.id == "a-new", "a right tap advances to the next card")
        try expect(cursor.move(1) && cursor.shown.id == "b-new", "forward navigation skips notes and chooses the following owner's first unread story")
        try expect(cursor.move(-1) && cursor.shown.id == "b-seen", "previous can reveal an earlier seen card")
        try expect(cursor.move(-1) && cursor.shown.id == "a-new", "backward across owners selects the preceding owner's last story")
        _ = cursor.move(1)
        try expect(!cursor.move(1) && cursor.shown.id == "b-new", "the end closes instead of overflowing array indices")
        try expect(StoryCursor(people: people, start: "note") == nil && StoryCursor(people: [], start: "a") == nil, "note-only and empty selections cannot create a viewer")
        let own = StoryPerson(id: "self", name: "You", up: true, seenFirst: true, own: true, cards: [StoryCard(line("self", "own", seen: true))!])
        try expect(StoryCursor(people: [own], start: "self")?.shown.id == "own", "all-seen own stories start at the beginning")
    }

    private static func partialReads() throws {
        let empty = StoryRead(["lines": [String]()])
        try expect(empty.lines == [] && empty.notesLoaded && empty.storiesLoaded, "legacy successful empty reads still confirm no updates")
        for response: [String: Any]? in [nil, [:], ["lines": NSNull()], ["lines": 3]] {
            let failed = StoryRead(response)
            try expect(failed.lines == nil && !failed.notesLoaded && !failed.storiesLoaded, "missing or malformed line arrays cannot pretend notes are empty")
        }
        let malformedFlags = StoryRead(["lines": [String](), "notes_loaded": NSNull(), "stories_loaded": "yes"])
        try expect(!malformedFlags.notesLoaded && !malformedFlags.storiesLoaded, "explicit malformed completeness flags cannot confirm missing notes or stories")
        var people = StoryLines.people(["a\tAlice\t1\t0"], account: "self")
        StoryLines.fill(&people, asked: ["a"], lines: [line("a", "kept-note", kind: "note", text: "Still here"), line("a", "old-photo")], opened: [])
        let partial = StoryRead(["lines": [line("a", "new-photo")], "notes_loaded": false, "stories_loaded": true])
        StoryLines.fill(&people, asked: ["a"], lines: partial.lines!, opened: [], notesLoaded: partial.notesLoaded, storiesLoaded: partial.storiesLoaded)
        try expect(people[0].note?.id == "kept-note" && people[0].stories.map(\.id) == ["new-photo"], "a missing note read retains words while replacing successfully loaded stories")
        var problems = StoryProblems()
        problems.record(partial, for: ["a"])
        try expect(problems.message == "Some notes couldn’t load." && problems.people == ["a"], "a notes-only failure names notes and remains individually retryable")
        let storiesFailed = StoryRead(["lines": [line("a", "new-note", kind: "note", text: "Updated")], "notes_loaded": true, "stories_loaded": false])
        StoryLines.fill(&people, asked: ["a"], lines: storiesFailed.lines!, opened: [], notesLoaded: storiesFailed.notesLoaded, storiesLoaded: storiesFailed.storiesLoaded)
        problems.record(storiesFailed, for: ["a"])
        try expect(people[0].note?.id == "new-note" && people[0].stories.map(\.id) == ["new-photo"], "a missing story read retains stories while replacing successfully loaded notes")
        try expect(problems.message == "Some stories couldn’t load.", "story-only failure leaves the successful notes available")
        StoryLines.fill(&people, asked: ["a"], lines: [], opened: [])
        problems.record(empty, for: ["a"])
        try expect(people[0].cards == [] && problems.message.isEmpty && problems.people.isEmpty, "a complete successful retry can clear genuinely empty content and its warning")
    }

    private static func receipts() throws {
        var reads = StoryReads()
        try expect(!reads.view("off", own: false, sharing: false, online: true), "opening with receipts off makes no send eligible")
        try expect(reads.opened.contains("off") && reads.attempted.isEmpty, "receipts off still marks the local ring as read")
        try expect(!reads.view("mine", own: true, sharing: true, online: true), "own stories never send read receipts")
        try expect(!reads.view("offline", own: false, sharing: true, online: false), "offline viewing cannot send a receipt")
        try expect(reads.view("off", own: false, sharing: true, online: true), "reopening after enabling receipts can tell the owner")
        try expect(!reads.view("off", own: false, sharing: true, online: true), "a story receipt is attempted at most once per tray session")
        try expect(reads.attempted == ["off"], "own, offline and disabled views never enter the attempted ledger")
        try expect(!reads.view("", own: false, sharing: true, online: true) && !reads.opened.contains(""), "empty IDs never become read work")
    }

    private static func timingAndGeometry() throws {
        var clock = StoryClock()
        clock.tick(4, ready: false, paused: false)
        try expect(clock.progress == 0, "photos do not elapse while loading")
        clock.tick(2, ready: true, paused: false)
        try expect(abs(clock.progress - 1.0 / 3) < 0.0001, "photos have Android's six-second duration")
        clock.tick(30, ready: true, paused: true)
        try expect(clock.elapsed == 2, "holding, writing, dialogs and background pause the same clock")
        for invalid in [Double.nan, Double.infinity, -1, 0] { clock.tick(invalid, ready: true, paused: false) }
        try expect(clock.elapsed == 2, "invalid timer intervals cannot skip a story")
        clock.tick(5, ready: true, paused: false)
        try expect(clock.finished && clock.progress == 1, "photo completion is clamped and signals advancement")
        let landscape = StoryPhotoLayout.fit(width: 1920, height: 1080)!
        try expect(landscape.x == 0 && landscape.width == 1080 && landscape.height == 607.5 && landscape.y == 656.25, "landscape photos fit the portrait canvas without cropping")
        let portrait = StoryPhotoLayout.fit(width: 1080, height: 1920)!
        try expect(portrait.x == 0 && portrait.y == 0 && portrait.width == 1080 && portrait.height == 1920, "portrait photos fill the Android-sized 1080 by 1920 canvas")
        let square = StoryPhotoLayout.fit(width: 800, height: 800)!
        try expect(square.y == 420 && square.width == square.height, "square photos stay centered and undistorted")
        try expect(StoryPhotoLayout.fit(width: 0, height: 100) == nil && StoryPhotoLayout.fit(width: .infinity, height: 100) == nil && StoryPhotoLayout.fit(width: 100, height: .nan) == nil, "invalid dimensions never reach a graphics allocation")
    }

    private static func audiencesAndOutcomes() throws {
        try expect(StoryMutation(0) == .done && StoryMutation(1) == .refused && StoryMutation(2) == .unknown, "mutation statuses map to Rust's three outcomes")
        try expect(StoryMutation(nil) == .unknown && StoryMutation(55) == .unknown, "missing and future acknowledgements are never success")
        try expect(StoryMutation(1).restoreDraft && !StoryMutation(2).restoreDraft && !StoryMutation(0).restoreDraft, "only a definite refusal restores the same reply for another send")
        try expect(StoryAudience(["name": "Friends", "about": "Only your friends"])?.about == "Only your friends", "photo consent uses the server's audience explanation")
        try expect(StoryAudience(["name": "Public", "about": ""])?.name == "Public", "a known audience may have an empty explanation")
        for invalid: [String: Any] in [[:], ["name": "", "about": ""], ["name": " ", "about": ""], ["name": "Friends"], ["name": 7, "about": ""]] {
            try expect(StoryAudience(invalid) == nil, "unknown audiences cannot enable sharing")
        }
    }

    private static func commands() throws {
        try expect(StoryRules.validReply(" hi ") && !StoryRules.validReply(" \n "), "reply validation rejects whitespace-only drafts")
        try expect(StoryRules.validReply(String(repeating: "a", count: 8192)) && !StoryRules.validReply(String(repeating: "a", count: 8193)), "text respects the Rust bridge's eight-KiB byte limit")
        try expect(StoryRules.validReply(String(repeating: "🐦", count: 2048)) && !StoryRules.validReply(String(repeating: "🐦", count: 2049)), "the reply cap counts UTF-8 bytes including emoji")
        let reply = StoryCommand.reply(story: "opaque==", thread: "sealed-route", text: " hi ", picture: "/tmp/generated.jpg", width: 270, height: 480)
        try expect(reply.valid && reply.operation == "story_reply" && reply.thread == "sealed-route", "story replies use the real story_reply operation and resolved chat route")
        try expect(reply.fields["story"] as? String == "opaque==" && reply.fields["text"] as? String == "hi" && reply.fields["picture"] as? String == "/tmp/generated.jpg", "story and attachment identifiers cross the bridge unchanged")
        let noImage = StoryCommand.reply(story: "opaque", thread: "route", text: "Hi", picture: "/tmp/generated.jpg", width: 0, height: 480)
        try expect(noImage.fields["picture"] == nil && noImage.fields["width"] == nil, "an invalid optional thumbnail is omitted")
        try expect(!StoryCommand.reply(story: "opaque", thread: "", text: "Hi", picture: nil, width: nil, height: nil).valid, "a reply never guesses a missing direct thread")
        for emoji in StoryRules.reactions { try expect(StoryCommand.react(story: "opaque", emoji: emoji).valid, "all seven Android reactions are accepted") }
        try expect(!StoryCommand.react(story: "opaque", emoji: "not-an-emoji").valid && !StoryCommand.delete(story: "").valid, "invalid story actions cannot be transmitted")
        try expect(StoryCommand.photo(path: "/tmp/generated.jpg").operation == "new_story_photo" && StoryCommand.delete(story: "opaque").operation == "delete_story", "photo and deletion use actual Rust operation names")
    }

    @MainActor private static func transport() async throws {
        let origin = StoryEnvironment(enabled: true, online: true, foreground: true, account: "generated-account", session: 17)
        var current = origin
        var calls: [(operation: String, fields: [String: Any], thread: String)] = []
        let command = StoryCommand.react(story: "generated-story", emoji: "❤️")
        let ask: StoryActions.Ask = { operation, fields, thread in calls.append((operation, fields, thread)); return ["ok": true, "done": 0] }
        let confirmed = await StoryActions.send(command, from: origin, current: { current }, ask: ask)
        try expect(confirmed == .done && calls.count == 1, "one explicit mutation produces exactly one bridge call")
        try expect(calls[0].operation == "story_react" && calls[0].fields["story"] as? String == "generated-story" && calls[0].thread.isEmpty, "reactions keep account-level routing and the opaque story ID")
        for blocked in 0..<6 {
            current = origin
            switch blocked {
            case 0: current.enabled = false
            case 1: current.online = false
            case 2: current.foreground = false
            case 3: current.account = "other-account"
            case 4: current.session = 18
            default: current.session = nil
            }
            let refused = await StoryActions.send(command, from: origin, current: { current }, ask: ask)
            try expect(refused == .refused && calls.count == 1, "disabled, offline, background and changed scopes send nothing (\(blocked))")
        }
        current = origin
        let unknown = await StoryActions.send(command, from: origin, current: { current }, ask: { operation, fields, thread in
            calls.append((operation, fields, thread)); throw TransportFailure.disconnected
        })
        try expect(unknown == .unknown && calls.count == 2, "a transport failure remains unknown and is never retried")
        let noAck = await StoryActions.send(command, from: origin, current: { current }, ask: { _, _, _ in ["ok": true] })
        try expect(noAck == .unknown, "envelope success without a mutation acknowledgement is not a confirmed send")
        let denied = await StoryActions.send(command, from: origin, current: { current }, ask: { _, _, _ in ["done": 1] })
        try expect(denied == .refused, "server refusal remains distinct from uncertainty")
        let invalid = await StoryActions.send(.photo(path: ""), from: origin, current: { current }, ask: ask)
        try expect(invalid == .refused && calls.count == 2, "invalid commands are rejected before the bridge")
        let cancelled = Task { @MainActor in await StoryActions.send(command, from: origin, current: { origin }, ask: ask) }
        cancelled.cancel()
        let cancelledResult = await cancelled.value
        try expect(cancelledResult == .refused && calls.count == 2, "cancelled UI work cannot start a story mutation")
        let reply = StoryCommand.reply(story: "generated-story", thread: "generated-encrypted-chat", text: "Synthetic reply", picture: nil, width: nil, height: nil)
        _ = await StoryActions.send(reply, from: origin, current: { origin }, ask: ask)
        try expect(calls.last?.operation == "story_reply" && calls.last?.thread == "generated-encrypted-chat", "encrypted replies use the resolved route rather than an owner ID")
    }
}
