import Foundation

// Synthetic, in-process bridge only. Run with NoteBehavior.sh; no account or network is used.
@main @MainActor struct NoteBehaviorTests {
    private static var checks = 0
    private static let now = Date(timeIntervalSince1970: 1_800_000_000)

    private static func expect(_ condition: @autoclosure () -> Bool, _ message: String, line: UInt = #line) {
        checks += 1
        guard condition() else { fatalError("Note behavior line \(line): \(message)") }
    }

    private struct Call {
        let operation: String
        let fields: [String: Any]
        let thread: String
    }

    private enum SyntheticFailure: Error { case unavailable }

    @MainActor private final class Fixture {
        var environment = NoteEnvironment(enabled: true, online: true, account: "111", session: 7, sendingAllowed: true)
        var clock = NoteBehaviorTests.now
        var calls: [Call] = []
        var audience = "FRIENDS"
        var thread: String? = "synthetic-chat-222"
        var outcome: [String: Any] = ["done": 0]
        var failures = Set<String>()
        var onAsk: ((Call) async throws -> [String: Any])?

        func controller(_ target: NoteTarget? = nil) -> NoteController {
            let controller = NoteController(target: target, now: { self.clock })
            controller.configure(environment: { self.environment }, ask: { operation, fields, thread in
                let call = Call(operation: operation, fields: fields, thread: thread)
                self.calls.append(call)
                if self.failures.contains(operation) { throw SyntheticFailure.unavailable }
                if let onAsk = self.onAsk { return try await onAsk(call) }
                switch operation {
                case "note_audience": return ["audience": self.audience]
                case "chat_with": return ["thread": self.thread.map { $0 as Any } ?? NSNull()]
                case "activity": return [:]
                case "story_seen": return ["told": true]
                default: return self.outcome
                }
            })
            return controller
        }

        func count(_ operation: String) -> Int { calls.filter { $0.operation == operation }.count }
    }

    private static func note(owner: String = "222", thread: String? = nil, answer: Bool = true, seen: Bool = true,
                             at: Date? = nil) -> NoteTarget {
        NoteTarget(id: "c3ludGhldGljLW5vdGU=", person: owner, name: "Synthetic Friend", text: "Lunch after work?",
                   title: "Synthetic song title", artist: "Synthetic artist", at: at ?? now.addingTimeInterval(-3_600), answer: answer, thread: thread, seen: seen)
    }

    static func main() async {
        limits()
        entryAdapter()
        await gates()
        await audiences()
        await lateAudience()
        await shares()
        await deletions()
        await replies()
        await receipts()
        await staleResponses()
        await overlappingActions()
        print("NoteBehaviorTests: \(checks) checks passed (synthetic bridge; no network).")
    }

    private static func limits() {
        expect(NoteRules.limit == 60, "the Rust limit is 60 UTF-16 units")
        expect(!NoteRules.valid(" \n  "), "blank notes are refused")
        expect(NoteRules.valid("Hello\nthere"), "line breaks are supported")
        expect(!NoteRules.valid("Hi\tthere"), "embedded tabs are control characters")
        expect(!NoteRules.valid("Hi\rthere"), "embedded carriage returns are refused")
        expect(!NoteRules.valid("Hi\u{0}there"), "embedded NUL is refused")
        expect(NoteRules.valid(String(repeating: "a", count: 60)), "exact ASCII boundary")
        expect(!NoteRules.valid(String(repeating: "a", count: 61)), "one unit too many")
        expect(NoteRules.clipped(String(repeating: "a", count: 61)).utf16.count == 60, "pastes are clipped")
        expect(NoteRules.clipped(String(repeating: "a", count: 59) + "🙂") == String(repeating: "a", count: 59), "no split surrogate pair")
        expect(NoteRules.clipped(String(repeating: "a", count: 58) + "🙂").utf16.count == 60, "emoji at exact boundary")
        let family = "👨‍👩‍👧‍👦"
        expect(NoteRules.clipped(String(repeating: "x", count: 55) + family) == String(repeating: "x", count: 55), "whole joined emoji is retained or omitted")
        let accent = "e\u{301}"
        expect(NoteRules.clipped(String(repeating: "x", count: 59) + accent) == String(repeating: "x", count: 59), "no split combining sequence")
        expect(NoteRules.validReply(String(repeating: "x", count: 2_000)), "Android's reply limit is accepted")
        expect(!NoteRules.validReply(String(repeating: "x", count: 2_001)), "reply limit is enforced")
        expect(!NoteRules.validReply("\n   "), "blank replies are refused")
        expect(NoteRules.trimmed("  A thought\n") == "A thought", "trim once before sending")
        expect(NoteEnvironment().enabled == false, "the feature defaults off")
        expect(NoteOutcome(["done": 0]) == .done && NoteOutcome(["done": 1]) == .failed, "Rust's numeric result codes")
        expect(NoteOutcome([:]) == .unknown && NoteOutcome(["done": "0"]) == .unknown, "an envelope or string is not confirmation")
        expect(NoteOutcome(["done": 2]) == .unknown && NoteOutcome(["done": 99]) == .unknown, "unknown codes never report success")
        let booleans = try! JSONSerialization.jsonObject(with: Data("{\"done\":false}".utf8)) as! [String: Any]
        expect(NoteOutcome(booleans) == .unknown, "JSON false must not bridge to the integer success code")
    }

    private static func entryAdapter() {
        let parts = ["222", "synthetic-story-id", "1799996400", "1", "1", "note", "Synthetic song", "Synthetic artist", "1200", "A line\nwith\ta tab"]
        let entry = NoteEntry(person: "222", name: "Synthetic Friend", own: true, parts: parts, thread: "synthetic-chat")
        let target = NoteTarget(entry)
        expect(target.id == "synthetic-story-id" && target.person == "222", "the story ID is never replaced by a numeric note ID")
        expect(target.text == parts[9] && target.title == parts[6] && target.artist == parts[7], "note text and song metadata stay intact")
        expect(target.thread == "synthetic-chat" && target.answer && target.seen, "reply and seen metadata travel through the public adapter")
        expect(target.from == 1_200, "musical note playback keeps the exact Android millisecond offset")
        expect(!target.own("111") && target.own("222"), "ownership uses the current account, not an entry's flag")
        let malformed = NoteTarget(NoteEntry(person: "222", name: "Synthetic Friend", own: false, parts: []))
        expect(malformed.id.isEmpty && !malformed.answer, "an incomplete tray item cannot mutate a card")
        expect(!target.expired(at: target.at.addingTimeInterval(86_399)), "still visible before 24 hours")
        expect(target.expired(at: target.at.addingTimeInterval(86_400)), "expired at exactly 24 hours")
    }

    private static func gates() async {
        for mode in 0..<5 {
            let fixture = Fixture()
            switch mode {
            case 0: fixture.environment.enabled = false
            case 1: fixture.environment.online = false
            case 2: fixture.environment.account = nil
            case 3: fixture.environment.session = nil
            default: fixture.environment.foreground = false
            }
            let composer = fixture.controller()
            composer.text("Synthetic thought")
            await composer.prepare()
            await composer.loadAudience()
            await composer.share()
            let own = fixture.controller(note(owner: "111"))
            await own.prepare()
            await own.delete()
            let other = fixture.controller(note(seen: false))
            other.reply("Hello")
            await other.prepare()
            await other.findThread()
            await other.sendReply()
            expect(fixture.calls.isEmpty, "disabled/offline/signed-out/missing-session paths do no work: \(mode)")
            expect(!composer.canShare && !own.canDelete && !other.canReply, "mutations are disabled: \(mode)")
            expect(composer.state.text == "Synthetic thought", "offline text remains in the sheet: \(mode)")
        }
    }

    private static func audiences() async {
        let fixture = Fixture()
        let controller = fixture.controller()
        controller.text("  Hello  ")
        controller.choose(.anyone)
        await controller.share()
        expect(fixture.calls.isEmpty && controller.state.audience == nil, "no guessed audience before the server answers")
        await controller.prepare()
        expect(controller.state.audience == .friends && controller.canShare, "use the server's default audience")
        expect(controller.state.choices == [.contacts, .friends, .anyone], "custom cannot be invented")
        controller.choose(.custom)
        expect(controller.state.audience == .friends, "unavailable custom audience cannot be chosen")
        fixture.audience = "CUSTOM"
        await controller.loadAudience()
        expect(controller.state.audience == .custom && controller.state.choices.contains(.custom), "a saved custom audience is supported")
        fixture.audience = "UNKNOWN"
        let unsupported = fixture.controller()
        await unsupported.prepare()
        expect(unsupported.state.audience == nil && unsupported.state.audienceError != nil && !unsupported.canShare, "unrecognized audience fails closed")
        fixture.failures.insert("note_audience")
        let failed = fixture.controller()
        failed.text("Keep this")
        await failed.prepare()
        expect(failed.state.audienceError != nil && failed.state.text == "Keep this", "audience failure preserves the draft")
        fixture.failures.remove("note_audience")
        fixture.audience = "CONTACTS"
        await failed.loadAudience()
        expect(failed.state.audience == .contacts && failed.state.audienceError == nil, "audience lookup can be explicitly retried")
    }

    private static func lateAudience() async {
        let fixture = Fixture()
        let controller = fixture.controller()
        await controller.prepare()
        fixture.onAsk = { _ in controller.choose(.anyone); return ["audience": "CONTACTS"] }
        await controller.loadAudience()
        expect(controller.state.audience == .anyone, "a late response cannot overwrite the user's new choice")
        fixture.onAsk = nil
        fixture.audience = "FRIENDS"
        await controller.loadAudience()
        expect(controller.state.audience == .anyone, "later reloads retain an earlier explicit audience choice")
        let customFixture = Fixture()
        customFixture.audience = "CUSTOM"
        let custom = customFixture.controller()
        await custom.prepare()
        customFixture.audience = "CONTACTS"
        await custom.loadAudience()
        expect(custom.state.audience == .contacts && !custom.state.choices.contains(.custom), "withdrawn custom audience cannot be sent")
    }

    private static func shares() async {
        let fixture = Fixture()
        let controller = fixture.controller()
        await controller.prepare()
        controller.text("  Synthetic thought  ")
        controller.choose(.contacts)
        await controller.share()
        let call = fixture.calls.last!
        expect(call.operation == "new_note" && call.thread.isEmpty, "creation uses the note bridge directly")
        expect(call.fields["text"] as? String == "Synthetic thought" && call.fields["audience"] as? String == "CONTACTS", "submit the user's trimmed words and chosen audience")
        expect(call.fields.count == 2 && call.fields["song"] == nil, "no media operation or song creation field")
        expect(controller.state.completed == .share && controller.state.busy == nil, "confirmation completes the share")
        await controller.share()
        expect(fixture.count("new_note") == 1, "confirmed shares cannot be submitted twice")
        let refusedFixture = Fixture()
        refusedFixture.outcome = ["done": 1]
        let refused = refusedFixture.controller()
        await refused.prepare()
        refused.text("A kept draft")
        await refused.share()
        expect(refused.state.message != nil && refused.state.text == "A kept draft" && refused.canShare, "definite refusal keeps the draft editable")
        expect(refusedFixture.count("new_note") == 1, "a refusal does not automatically retry")
        refusedFixture.outcome = ["done": 0]
        await refused.share()
        expect(refused.state.completed == .share && refusedFixture.count("new_note") == 2, "the user can explicitly retry a definite refusal")
        for outcome in [["done": 2], ["done": 7], [:]] {
            let unknownFixture = Fixture()
            unknownFixture.outcome = outcome
            let unknown = unknownFixture.controller()
            await unknown.prepare()
            unknown.text("Possibly shared")
            await unknown.share()
            await unknown.share()
            unknown.text("Do not overwrite")
            expect(unknown.state.unconfirmed == .share && unknown.state.completed == nil && !unknown.canShare, "unknown results must not claim success or allow a duplicate")
            expect(unknownFixture.count("new_note") == 1 && unknown.state.text == "Possibly shared", "unconfirmed draft is retained and sent only once")
        }
        let errorFixture = Fixture()
        errorFixture.failures.insert("new_note")
        let error = errorFixture.controller()
        await error.prepare()
        error.text("Might have reached Messenger")
        await error.share()
        expect(error.state.unconfirmed == .share && error.state.message?.contains("confirm") == true, "transport errors have an uncertain outcome")
    }

    private static func deletions() async {
        let fixture = Fixture()
        let other = fixture.controller(note())
        await other.delete()
        other.compose()
        expect(fixture.calls.isEmpty && !other.state.composing, "another person's note cannot be deleted or replaced")
        let entry = NoteEntry(person: "111", name: "Synthetic Self", own: true,
                              parts: ["111", "note-77", "1799996400", "1", "0", "note", "", "", "", "My synthetic note"])
        let own = fixture.controller(NoteTarget(entry))
        await own.prepare()
        expect(fixture.calls.isEmpty && own.canDelete, "viewing one's own note performs no reply lookup")
        own.compose()
        expect(own.state.composing, "own note offers a replacement composer")
        own.showNote()
        expect(!own.state.composing, "replacement composer can return to the note")
        await own.delete()
        expect(fixture.calls.last?.operation == "delete_story" && fixture.calls.last?.fields["story"] as? String == "note-77", "delete routes the exact own-note story ID")
        expect(own.state.completed == .delete, "confirmed delete completes")
        await own.delete()
        expect(fixture.count("delete_story") == 1, "delete is single submission")
        let pendingFixture = Fixture()
        pendingFixture.outcome = ["done": 2]
        let pending = pendingFixture.controller(note(owner: "111"))
        await pending.delete()
        pending.compose()
        await pending.delete()
        expect(pending.state.unconfirmed == .delete && !pending.state.composing, "unknown deletion prevents a conflicting replacement")
        expect(pendingFixture.count("delete_story") == 1, "unknown deletion is never retried")
    }

    private static func replies() async {
        let fixture = Fixture()
        let controller = fixture.controller(note())
        controller.reply("  A synthetic reply  ")
        expect(!controller.canReply, "reply waits for an existing direct chat")
        await controller.prepare()
        let lookup = fixture.calls.first!
        expect(lookup.operation == "chat_with" && lookup.fields["person"] as? String == "222", "look up only the note owner's existing chat")
        expect(controller.canReply && controller.state.thread == "synthetic-chat-222", "existing direct chat enables the reply")
        await controller.sendReply()
        let sent = fixture.calls.last!
        expect(sent.operation == "story_reply" && sent.thread == "synthetic-chat-222", "reply uses the allowed Rust story_reply bridge")
        expect(sent.fields["story"] as? String == "c3ludGhldGljLW5vdGU=" && sent.fields["text"] as? String == "A synthetic reply", "reply quotes the selected note by exact ID")
        expect(sent.fields.count == 2 && controller.state.completed == .reply, "text reply is confirmed with no media fields")
        await controller.sendReply()
        expect(fixture.count("story_reply") == 1, "reply is never double sent")
        expect(fixture.calls.allSatisfy { !["story_song", "story_file", "story_piece", "new_chat"].contains($0.operation) }, "viewing and replying fetch no music and create no conversations")
        let missingFixture = Fixture()
        missingFixture.thread = nil
        let missing = missingFixture.controller(note())
        await missing.prepare()
        await missing.prepare()
        missing.reply("Hi")
        await missing.sendReply()
        expect(missing.state.threadChecked && missing.state.thread == nil && missingFixture.count("chat_with") == 1, "missing direct chat has a stable empty state")
        expect(missingFixture.count("story_reply") == 0, "no guessed thread or raw text fallback")
        for target in [note(answer: false), note(owner: "111"), note(at: now.addingTimeInterval(-86_400))] {
            let blockedFixture = Fixture()
            let blocked = blockedFixture.controller(target)
            await blocked.prepare()
            blocked.reply("Hello")
            await blocked.sendReply()
            expect(!blocked.canReply && blockedFixture.count("story_reply") == 0, "closed, own, and expired notes cannot receive replies")
        }
        let expiryFixture = Fixture()
        let expiry = expiryFixture.controller(note(thread: "synthetic-chat"))
        expiry.reply("Ready")
        expect(expiry.canReply, "known direct chat can reply while note is fresh")
        expiryFixture.clock = now.addingTimeInterval(82_800)
        await expiry.sendReply()
        expect(expiryFixture.count("story_reply") == 0, "expiry is rechecked when the send is tapped")
        let refusedFixture = Fixture()
        refusedFixture.outcome = ["done": 1]
        let refused = refusedFixture.controller(note(thread: "synthetic-chat"))
        refused.reply(String(repeating: "x", count: 1_999) + "🙂")
        expect(refused.state.reply.utf16.count == 1_999, "reply clipping also preserves an emoji at the limit")
        refused.reply("Keep this reply")
        await refused.sendReply()
        expect(refused.state.reply == "Keep this reply" && refused.canReply && refused.state.message != nil, "refused reply remains editable")
        refusedFixture.outcome = ["done": 2]
        await refused.sendReply()
        await refused.sendReply()
        expect(refused.state.unconfirmed == .reply && refusedFixture.count("story_reply") == 2, "uncertain reply cannot be retried")
        let failedFixture = Fixture()
        failedFixture.failures.insert("chat_with")
        let failed = failedFixture.controller(note())
        await failed.prepare()
        expect(failed.state.threadError != nil && !failed.state.threadChecked, "lookup failures can be retried explicitly")
        failedFixture.failures.remove("chat_with")
        await failed.findThread()
        expect(failed.state.threadError == nil && failed.state.thread != nil, "lookup retry recovers without losing the note")
    }

    private static func receipts() async {
        let fixture = Fixture()
        let controller = fixture.controller(note(thread: "synthetic-chat", seen: false))
        await controller.prepare()
        await controller.prepare()
        expect(fixture.calls.map(\.operation) == ["activity", "story_seen"], "visible note receipt is gated and attempted once")
        expect(fixture.calls.last?.fields["story"] as? String == controller.target?.id, "receipt names only the visible card")
        let privateFixture = Fixture()
        privateFixture.environment.shareActivity = false
        let privateNote = privateFixture.controller(note(thread: "synthetic-chat", seen: false))
        await privateNote.prepare()
        expect(privateFixture.calls.isEmpty, "read-receipt opt-out is respected")
        let changedFixture = Fixture()
        changedFixture.onAsk = { _ in changedFixture.environment.shareActivity = false; return [:] }
        await changedFixture.controller(note(thread: "synthetic-chat", seen: false)).prepare()
        expect(changedFixture.count("story_seen") == 0, "opt-out during the activity update prevents the receipt")
    }

    private static func staleResponses() async {
        for action in 0..<3 {
            let fixture = Fixture()
            let controller = fixture.controller()
            controller.text("A private draft")
            fixture.onAsk = { _ in
                if action == 0 { fixture.environment.account = "333" }
                else if action == 1 { fixture.environment.session = 8 }
                else { fixture.environment.enabled = false }
                return ["audience": "PUBLIC"]
            }
            await controller.prepare()
            expect(controller.state.audience == nil && !controller.state.audienceLoading, "stale audience response is discarded: \(action)")
        }
        let fixture = Fixture()
        let controller = fixture.controller()
        await controller.prepare()
        controller.text("Old account's draft")
        fixture.environment.account = "333"
        controller.configure(environment: { fixture.environment }, ask: { _, _, _ in fatalError("stale controller must not submit") })
        await controller.share()
        expect(!controller.canShare && fixture.count("new_note") == 0, "reconfiguration cannot send a former account's draft")
        let mutationFixture = Fixture()
        let mutation = mutationFixture.controller()
        await mutation.prepare()
        mutation.text("Synthetic thought")
        mutationFixture.onAsk = { _ in mutationFixture.environment.account = nil; return ["done": 0] }
        await mutation.share()
        expect(mutation.state.completed == nil && mutation.state.busy == nil, "old account's mutation cannot complete on a new account's UI")
        let replacedFixture = Fixture()
        let replaced = replacedFixture.controller()
        await replaced.prepare()
        replaced.text("Maybe shared by old session")
        replacedFixture.onAsk = { _ in replacedFixture.environment.session = 14; return ["done": 0] }
        await replaced.share()
        await replaced.share()
        expect(replaced.state.unconfirmed == .share && replacedFixture.count("new_note") == 1, "session replacement during a send cannot enable a duplicate")
        let lookupFixture = Fixture()
        let lookup = lookupFixture.controller(note())
        lookupFixture.onAsk = { _ in lookupFixture.environment.session = 11; return ["thread": "stale-thread"] }
        await lookup.prepare()
        expect(lookup.state.thread == nil && !lookup.state.threadChecked, "stale chat lookup cannot install a thread")
    }

    private static func overlappingActions() async {
        let fixture = Fixture()
        let controller = fixture.controller()
        await controller.prepare()
        controller.text("One tap")
        fixture.onAsk = { _ in
            expect(controller.state.busy == .share && !controller.canShare, "share is busy before awaiting the bridge")
            await controller.share()
            controller.text("Changed while sending")
            expect(controller.state.text == "One tap", "in-flight draft is held stable")
            return ["done": 0]
        }
        await controller.share()
        expect(fixture.count("new_note") == 1 && controller.state.completed == .share, "overlapping taps produce one mutation")
        let canceledFixture = Fixture()
        let canceled = canceledFixture.controller()
        await canceled.prepare()
        canceled.text("Still uncertain")
        canceledFixture.onAsk = { _ in throw CancellationError() }
        await canceled.share()
        expect(canceled.state.unconfirmed == .share, "cancellation after submission cannot be mistaken for a definite refusal")
    }
}
