import Foundation

/// Only synthetic texts and temporary files reach the production outbox in these checks.
@main @MainActor enum OfflineSendTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () throws -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if try !value() { throw Failed(description: "Line \(line): \(words)") }
    }
    private static func ledger(_ folder: URL) -> URL { folder.appendingPathComponent("outbox/items.json") }
    private static func saved(_ folder: URL) throws -> [Outbox.Item] {
        try JSONDecoder().decode([Outbox.Item].self, from: Data(contentsOf: ledger(folder)))
    }
    private static func seed(_ rows: [Outbox.Item], _ folder: URL) throws {
        try FileManager.default.createDirectory(at: ledger(folder).deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(rows).write(to: ledger(folder), options: .atomic)
    }
    private static func open(_ folder: URL, online: Bool = false) -> (Outbox, Model) {
        let box = Outbox(), model = Model()
        if !online { model.session = nil }
        box.model = model
        box.actionRoute = { _ in .init(route: .plain, revision: 0) }
        box.checkActionRoute = { _ in .plain }
        box.actionOnline = { [weak model] _ in model?.phase == "live" }
        box.open(folder)
        return (box, model)
    }
    private static func drain(_ box: Outbox) async {
        await box.pump()
        for _ in 0..<12 { await Task.yield() }
        await box.pump()
    }
    private static func waiting(_ text: String, at: Date = Date(), state: Outbox.State = .waiting) -> Outbox.Item {
        Outbox.Item(thread: "synthetic-room", text: text, at: at, state: state,
            sendID: String(9_007_199_254_740_993 + Int64(text.utf8.reduce(0) { $0 + Int($1) })), textAttempted: false)
    }

    static func main() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-offline-send-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try await offlineAndRestart(root.appendingPathComponent("waiting"))
        try await manualAndUnknown(root.appendingPathComponent("manual"))
        try await ageAndLegacy(root.appendingPathComponent("legacy"))
        try await boundedRefusals(root.appendingPathComponent("refusals"))
        try await transportReceipts(root.appendingPathComponent("receipts"))
        try await persistence(root.appendingPathComponent("persistence"))
        try await identitiesAndEdits(root.appendingPathComponent("edits"))
        try await sizedTextAndExpiry(root.appendingPathComponent("sized"))
        try await scopes(root.appendingPathComponent("scopes"))
        print("Offline text sends: \(checks) production regression checks passed")
    }

    private static func offlineAndRestart(_ folder: URL) async throws {
        let (box, model) = open(folder)
        let first = Outbox.Item(thread: "synthetic-room", text: "@Generated offline",
            mentions: [.init(person: "generated-person", at: 0, length: 10)], reply: "synthetic-reply",
            at: Date().addingTimeInterval(-120))
        let link = "https://example.invalid/generated"
        let card = LinkDraft.Card(matched: link, page: ["url": link, "title": "Generated preview"])!
        box.send(first)
        box.send(Outbox.Item(thread: "synthetic-room", text: link, link: card))
        await drain(box)
        let texts = box.items
        try expect(model.calls.isEmpty && texts.allSatisfy { $0.state == .waiting } && box.busy, "texts stay queued beyond 90 seconds without calling a session")
        try expect(texts[0].sendID != texts[1].sendID && Int64(texts[0].sendID!)! > 9_007_199_254_740_992, "separate presses receive distinct exact 64-bit IDs")
        try expect(try saved(folder) == texts, "IDs and complete payloads are persisted before any connection")
        box.close()
        box.open(folder)
        try expect(box.items == texts && model.calls.isEmpty, "opening restores genuinely waiting modern texts without sending")
        model.session = 4
        model.answer = { call in
            if call.operation == "text" {
                let row = try saved(folder).first { $0.sendID == call.fields["send_id"] as? String }
                try expect(row?.state == .sending && row?.textAttempted == true, "durable handover intent precedes each bridge call")
            }
            return ["request": model.calls.count + 100]
        }
        await drain(box)
        try expect(model.sends.count == 2 && box.items.allSatisfy { $0.state == .sending }, "reconnection sends each queued text once")
        try expect(model.sends[0].fields["send_id"] as? String == texts[0].sendID && model.sends[1].fields["send_id"] as? String == texts[1].sendID, "reconnection reuses both persisted protocol IDs")
        try expect(model.sends[0].fields["reply"] as? String == "synthetic-reply" && (model.sends[0].fields["mentions"] as? [Row])?.count == 1, "text replies and mentions survive the retry lifecycle")
        try expect((model.sends[1].fields["card"] as? Row)?["title"] as? String == card.title, "a queued link keeps its approved card")
        let confirmations = box.items.map { ["request": $0.request!, "state": "confirmed"] as Row }
        await box.settle(confirmations)
        try expect(box.items.allSatisfy { $0.state == .sent } && !box.busy, "confirmation retires automatic work")
        box.close(); box.open(folder)
        await drain(box)
        try expect(box.items.isEmpty && model.sends.count == 2, "confirmed sends cannot reappear after restart")
        box.close()
    }

    private static func manualAndUnknown(_ folder: URL) async throws {
        let (box, model) = open(folder, online: true)
        box.send(.init(thread: "synthetic-room", text: "Synthetic manual retry"))
        await drain(box)
        let first = box.items[0], request = first.request!
        box.lost()
        await drain(box)
        try expect(box.items[0].state == .unsure && model.sends.count == 1, "a lost acknowledgement never triggers a silent retry")
        box.close(); box.open(folder)
        await drain(box)
        try expect(box.items[0].state == .unsure && model.sends.count == 1, "restart preserves uncertainty")
        let unsure = box.items[0]
        box.again(unsure); box.again(unsure)
        await drain(box)
        try expect(model.sends.count == 2 && box.items.count == 1 && box.items[0].request != request, "a repeated stale Retry tap creates one new request")
        try expect(box.items[0].sendID == first.sendID && model.sends[1].fields["send_id"] as? String == first.sendID, "explicit retry keeps the text's protocol identity")
        await box.settle([["request": request, "state": "confirmed"]])
        try expect(box.items[0].state == .sending, "late news of an earlier attempt cannot settle its retry")
        await box.settle([["request": box.items[0].request!, "state": "unconfirmed"]])
        await drain(box)
        try expect(box.items[0].state == .unsure && model.sends.count == 2, "an explicitly unconfirmed result requires another user choice")
        box.close()
        for code in ["answer", "no_account", "internal"] {
            let (unknown, port) = open(folder.appendingPathComponent(code), online: true)
            port.answer = { _ in throw Engine.Refused(code: code) }
            unknown.send(.init(thread: "synthetic-room", text: "Synthetic unknown outcome"))
            await drain(unknown)
            try expect(unknown.items[0].state == .unsure && port.sends.count == 1, "an ambiguous bridge error cannot be mistaken for a safe refusal (\(code))")
            unknown.close()
        }
        let (malformed, port) = open(folder.appendingPathComponent("malformed"), online: true)
        port.answer = { _ in [:] }
        malformed.send(.init(thread: "synthetic-room", text: "Synthetic missing request"))
        await drain(malformed)
        try expect(malformed.items[0].state == .unsure && port.sends.count == 1, "a success without a valid request is uncertain")
        malformed.close()
        let (ambiguous, receipt) = open(folder.appendingPathComponent("receipt"), online: true)
        ambiguous.send(.init(thread: "synthetic-room", text: "Synthetic unconfirmed failure"))
        await drain(ambiguous)
        await ambiguous.settle([["request": ambiguous.items[0].request!, "state": "failed", "reason": "unconfirmed"]])
        await drain(ambiguous)
        try expect(ambiguous.items[0].state == .unsure && receipt.sends.count == 1, "a failed receipt carrying an unconfirmed reason preserves the uncertainty prompt")
        ambiguous.close()
        let (rejected, refused) = open(folder.appendingPathComponent("rejected"), online: true)
        refused.answer = { _ in throw Engine.Refused(code: "read_only") }
        rejected.send(.init(thread: "synthetic-room", text: "Synthetic changed chat"))
        await drain(rejected)
        try expect(rejected.items[0].state == .failed && refused.sends.count == 1, "a permanently unwritable chat does not retry in the background")
        rejected.close()
    }

    private static func ageAndLegacy(_ folder: URL) async throws {
        let now = Date()
        var legacy = Outbox.Item(thread: "synthetic-room", text: "Synthetic legacy", state: .waiting)
        legacy.sendID = nil
        var sending = waiting("Synthetic handed over", state: .sending)
        sending.textAttempted = true
        var bad = waiting("Synthetic invalid identity"); bad.sendID = "0"
        var exhausted = waiting("Synthetic exhausted counter"); exhausted.textTries = 8
        var corrupt = waiting("Synthetic overflow counter"); corrupt.textTries = Int.max
        let rows = [waiting("Synthetic expired", at: now.addingTimeInterval(-86_401)),
            waiting("Synthetic recent", at: now.addingTimeInterval(-180)), legacy, sending,
            waiting("Synthetic unsure", state: .unsure), waiting("Synthetic failed", state: .failed),
            waiting("Synthetic confirmed", state: .sent), bad,
            waiting("Synthetic future clock", at: now.addingTimeInterval(3_600)),
            Outbox.Item(thread: "synthetic-room", file: .init(path: "/generated/file.txt", name: "file.txt", mime: "text/plain")), exhausted, corrupt]
        try seed(rows, folder)
        let (box, model) = open(folder)
        try expect(box.items.map(\.state) == [.failed, .waiting, .unsure, .unsure, .unsure, .failed, .failed, .failed, .failed, .failed, .failed], "only a recent modern never-handed-over text resumes; legacy delivery is uncertain and expired or nontext items stay terminal")
        await drain(box)
        try expect(model.calls.isEmpty && (try saved(folder)) == box.items, "restart normalization is durable and does not dispatch")
        let old = box.items.first { $0.id == legacy.id }!
        box.again(old)
        await drain(box)
        let retried = box.items.first { $0.id == old.id }!
        try expect(retried.state == .waiting && retried.sendID != nil && retried.textAttempted == false, "an explicit retry migrates a legacy item safely")
        model.session = 9
        await drain(box)
        try expect(model.sends.count == 2 && model.sends[0].fields["text"] as? String == "Synthetic recent", "reconnection sends only the two permitted texts in order")
        box.close()
    }

    private static func boundedRefusals(_ folder: URL) async throws {
        let first = waiting("Synthetic first"), second = waiting("Synthetic second")
        var eighth = waiting("Synthetic eighth"); eighth.textTries = 7
        let (box, model) = open(folder, online: true)
        try seed([first, second], folder)
        box.open(folder)
        model.answer = { _ in throw Engine.Refused(code: "refused") }
        await drain(box)
        try expect(model.sends.count == 1 && box.items[0].textTries == 1 && box.items[0].state == .waiting, "a definite refusal queues the same text with a bounded backoff")
        try expect(box.items[1].request == nil && box.items[0].textNextTry! > Date(), "later texts in that chat wait behind the refused text")
        var due = try saved(folder)
        due[0].textNextTry = Date().addingTimeInterval(-1)
        box.close(); try seed(due, folder); box.open(folder)
        model.answer = nil
        await drain(box)
        try expect(model.sends.count == 3 && model.sends[1].fields["send_id"] as? String == first.sendID && model.sends[2].fields["send_id"] as? String == second.sendID, "a due restart retry preserves identity and chat ordering")
        box.close(); try seed([eighth], folder); box.open(folder)
        model.answer = { _ in throw Engine.Refused(code: "refused") }
        let before = model.sends.count
        await drain(box)
        try expect(box.items[0].state == .failed && box.items[0].textTries == 8 && model.sends.count == before + 1, "eight connected refusals require manual retry")
        model.answer = nil
        box.again(box.items[0])
        await drain(box)
        try expect(box.items[0].sendID == eighth.sendID && box.items[0].textTries == 0 && box.items[0].state == .sending, "manual retry starts a fresh bounded wait with the same ID")
        box.close()
    }

    private static func persistence(_ folder: URL) async throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let blocked = folder.appendingPathComponent("not-a-directory")
        try Data("Synthetic obstruction".utf8).write(to: blocked)
        let (unwritable, port) = open(blocked, online: true)
        unwritable.send(.init(thread: "synthetic-room", text: "Synthetic cannot persist"))
        await drain(unwritable)
        try expect(unwritable.items[0].state == .failed && port.calls.isEmpty && !unwritable.write(), "failed initial persistence cannot send a text")
        unwritable.close()
        let damaged = folder.appendingPathComponent("damaged")
        try FileManager.default.createDirectory(at: ledger(damaged).deletingLastPathComponent(), withIntermediateDirectories: true)
        let broken = Data("Synthetic unreadable JSON".utf8)
        try broken.write(to: ledger(damaged))
        let (corrupt, blockedPort) = open(damaged, online: true)
        corrupt.send(.init(thread: "synthetic-room", text: "Synthetic cannot replace lost queue"))
        await drain(corrupt)
        try expect(blockedPort.calls.isEmpty && corrupt.items[0].state == .failed && (try Data(contentsOf: ledger(damaged))) == broken, "an unreadable journal is preserved and cannot silently become an empty writable queue")
        corrupt.close()
        let account = folder.appendingPathComponent("preflight")
        let (box, model) = open(account)
        box.send(.init(thread: "synthetic-room", text: "Synthetic write barrier"))
        await drain(box)
        let id = box.items[0].sendID
        try FileManager.default.removeItem(at: ledger(account))
        try FileManager.default.createDirectory(at: ledger(account), withIntermediateDirectories: false)
        model.session = 2
        await drain(box)
        try expect(box.items[0].state == .failed && model.calls.isEmpty && !box.write(), "a failed durable handover barrier prevents the bridge call")
        try FileManager.default.removeItem(at: ledger(account))
        try expect(box.write() && (try saved(account))[0].state == .failed, "a failed write is not cached as successfully written")
        await drain(box)
        try expect(model.calls.isEmpty, "restored disk access alone does not retry a failed text")
        box.again(box.items[0]); await drain(box)
        try expect(model.sends.count == 1 && box.items[0].sendID == id, "explicit retry after disk repair uses the original identity")
        box.close()

        let late = folder.appendingPathComponent("after-handover")
        let (sent, network) = open(late, online: true)
        var intent = Data()
        network.answer = { call in
            if call.operation == "text" {
                intent = try Data(contentsOf: ledger(late))
                try FileManager.default.removeItem(at: ledger(late))
                try FileManager.default.createDirectory(at: ledger(late), withIntermediateDirectories: false)
            }
            return ["request": 401]
        }
        sent.send(.init(thread: "synthetic-room", text: "Synthetic receipt write failure"))
        await drain(sent)
        try expect(network.sends.count == 1 && !sent.write(), "failure to save an accepted request never resends it")
        sent.close()
        try FileManager.default.removeItem(at: ledger(late))
        try intent.write(to: ledger(late))
        sent.open(late); await drain(sent)
        try expect(sent.items[0].state == .unsure && network.sends.count == 1, "the saved preflight intent makes a crash after acceptance uncertain")
        sent.close()

        let cancel = folder.appendingPathComponent("cancel")
        let (cancelled, offline) = open(cancel)
        cancelled.send(.init(thread: "synthetic-room", text: "Synthetic cancellation"))
        await drain(cancelled)
        let old = cancelled.items[0]
        try FileManager.default.removeItem(at: ledger(cancel))
        try FileManager.default.createDirectory(at: ledger(cancel), withIntermediateDirectories: false)
        let warnings = Toast.shown.count
        cancelled.forget(old)
        try expect(cancelled.items[0].state == .failed && Toast.shown.count == warnings + 1, "a failed cancellation save stays visible and explains the restart risk")
        offline.session = 3; await drain(cancelled)
        try expect(offline.calls.isEmpty, "a cancellation with failed persistence never resumes in this process")
        try FileManager.default.removeItem(at: ledger(cancel))
        cancelled.forget(old)
        cancelled.close(); cancelled.open(cancel); await drain(cancelled)
        try expect(cancelled.items.isEmpty && offline.calls.isEmpty, "a durable cancellation cannot resurrect after restart")
        cancelled.close()
    }

    private static func transportReceipts(_ folder: URL) async throws {
        for (state, reason) in [("not_sent", "not_connected"), ("failed", "never_left")] {
            let account = folder.appendingPathComponent(reason)
            let (box, model) = open(account, online: true)
            box.send(.init(thread: "synthetic-room", text: "Synthetic transport refusal"))
            await drain(box)
            let first = box.items[0]
            await box.settle([["request": first.request!, "state": state, "reason": reason]])
            await drain(box)
            try expect(box.items[0].state == .waiting && box.items[0].textAttempted == false && box.items[0].request == nil && model.sends.count == 1, "only an explicitly never-sent transport outcome returns to waiting (\(reason))")
            let tries = box.items[0].textTries
            await box.settle([["request": first.request!, "state": state, "reason": reason]])
            try expect(box.items[0].textTries == tries, "a repeated terminal snapshot cannot count the same failure twice")
            var due = try saved(account)
            due[0].textNextTry = Date().addingTimeInterval(-1)
            box.close(); try seed(due, account); box.open(account)
            await drain(box)
            try expect(model.sends.count == 2 && box.items[0].sendID == first.sendID, "a known transport refusal safely retries as the same message (\(reason))")
            box.close()
        }
        let (ended, port) = open(folder.appendingPathComponent("ended"), online: true)
        ended.send(.init(thread: "synthetic-room", text: "Synthetic ended request"))
        await drain(ended)
        await ended.settle([["request": ended.items[0].request!, "state": "failed", "reason": "session_ended"]])
        await drain(ended)
        try expect(ended.items[0].state == .unsure && port.sends.count == 1, "an ended session without never-left proof cannot silently resend")
        ended.close()
        let (permanent, rejected) = open(folder.appendingPathComponent("permanent"), online: true)
        permanent.send(.init(thread: "synthetic-room", text: "Synthetic permanent failure"))
        await drain(permanent)
        await permanent.settle([["request": permanent.items[0].request!, "state": "not_sent", "reason": "thread_changed"]])
        await drain(permanent)
        try expect(permanent.items[0].state == .failed && rejected.sends.count == 1, "a permanent never-sent failure still requires a user decision")
        permanent.close()
    }

    private static func identitiesAndEdits(_ folder: URL) async throws {
        let (box, model) = open(folder, online: true)
        box.send(.init(thread: "synthetic-room", text: "Synthetic original"))
        await drain(box)
        let original = box.items[0]
        await box.settle([["request": original.request!, "state": "failed"]])
        var edited = box.items[0]
        edited.text = "Synthetic changed draft"
        box.send(edited)
        await drain(box)
        try expect(box.items.count == 1 && model.sends.count == 1, "a stale row cannot enqueue a second payload under its UUID")
        edited.id = UUID()
        box.send(edited)
        await drain(box)
        try expect(box.items[1].sendID != original.sendID, "a new press with edited words gets a new protocol ID")
        box.again(edited)
        try expect(box.items.count == 2, "a stale failed snapshot cannot retry the currently sending row")
        box.again(box.items[0]); await drain(box)
        try expect(model.sends.last?.fields["text"] as? String == original.text && model.sends.last?.fields["send_id"] as? String == original.sendID, "retry uses the saved payload and its matching ID")
        let changed = await box.act("edit", ["message": "synthetic-saved", "text": "Synthetic edit"], message: "synthetic-saved", in: "synthetic-room", failed: "Synthetic failure")
        try expect(changed, "ordinary edits still use their action path")
        await box.settle(box.items.compactMap { item in item.request.map { ["request": $0, "state": "confirmed"] as Row } })
        await drain(box)
        try expect(model.calls.last?.operation == "edit" && model.calls.last?.fields["send_id"] == nil, "an edit cannot inherit a queued text's identity")
        box.close()
        let (noID, port) = open(folder.appendingPathComponent("no-id"), online: true)
        Engine.makesIDs = false
        noID.send(.init(thread: "synthetic-room", text: "Synthetic ID failure"))
        await drain(noID)
        try expect(noID.items[0].state == .failed && port.calls.isEmpty, "ID allocation failure never falls back to an unnamed send")
        Engine.makesIDs = true
        noID.again(noID.items[0]); await drain(noID)
        try expect(noID.items[0].sendID != nil && port.sends.count == 1, "explicit retry can allocate a previously unavailable ID")
        noID.close()
        let (unencodable, notSent) = open(folder.appendingPathComponent("unencodable"), online: true)
        unencodable.send(.init(thread: "synthetic-room", text: "Synthetic invalid date", at: Date(timeIntervalSince1970: .nan)))
        await drain(unencodable)
        try expect(unencodable.items[0].state == .failed && notSent.calls.isEmpty, "an unencodable journal cannot cross the send barrier")
        unencodable.again(unencodable.items[0]); await drain(unencodable)
        try expect(notSent.sends.count == 1, "explicit retry repairs the invalid time before persisting")
        unencodable.close()
    }

    private static func sizedTextAndExpiry(_ folder: URL) async throws {
        let (box, model) = open(folder)
        box.send(.init(thread: "synthetic-room", text: "👍", size: 2, at: Date().addingTimeInterval(-120)))
        await drain(box)
        let id = box.items[0].sendID
        try expect(box.items[0].state == .waiting && id != nil && model.calls.isEmpty, "a sized quick emoji is text under Android's waiting policy")
        box.close(); box.open(folder)
        model.session = 6
        await drain(box)
        try expect(model.sends.count == 1 && model.sends[0].operation == "large_emoji" && model.sends[0].fields["send_id"] as? String == id, "a sized emoji keeps its saved protocol ID across restart")
        box.send(.init(thread: "synthetic-room", text: "Synthetic expired behind sending", at: Date().addingTimeInterval(-86_401)))
        await drain(box)
        try expect(box.items[1].state == .failed && model.sends.count == 1, "an unrelated in-flight send cannot extend the 24-hour text deadline")
        box.close()
    }

    private static func scopes(_ folder: URL) async throws {
        let oldAccount = folder.appendingPathComponent("old"), nextAccount = folder.appendingPathComponent("next")
        let (box, model) = open(oldAccount, online: true)
        let old = Outbox.Item(thread: "synthetic-room", text: "Synthetic old account")
        model.answer = { call in
            if call.fields["text"] as? String == old.text {
                box.close(); box.open(nextAccount)
                model.session = 8
                // Deliberately reuse the UI UUID to make the generation guard observable.
                var next = old; next.text = "Synthetic next account"
                box.send(next)
                return ["request": 901]
            }
            return ["request": 902]
        }
        box.send(old); await drain(box)
        try expect(box.items.count == 1 && box.items[0].text == "Synthetic next account" && box.items[0].request == 902, "an old suspended pump cannot update an outbox opened for another account")
        try expect(model.sends.count == 2 && model.sends[0].fields["send_id"] as? String != model.sends[1].fields["send_id"] as? String, "each account's new press keeps its own protocol identity")
        box.close()
        let (lost, port) = open(folder.appendingPathComponent("lost-during-handover"), online: true)
        port.answer = { _ in lost.lost(); port.session = 2; return ["request": 777] }
        lost.send(.init(thread: "synthetic-room", text: "Synthetic simultaneous disconnect"))
        await drain(lost)
        try expect(lost.items[0].state == .unsure && lost.items[0].request == nil && port.sends.count == 1, "a late accepted reply cannot revive a disconnected attempt")
        lost.close()
    }
}
