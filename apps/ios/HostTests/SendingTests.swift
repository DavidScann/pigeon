import Foundation

@main @MainActor enum SendingTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () throws -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if try !value() { throw Failed(description: "Line \(line): \(message)") }
    }
    private static func drain(_ box: Outbox) async {
        for _ in 0..<12 { await Task.yield() }
        await box.pump()
        for _ in 0..<12 { await Task.yield() }
    }
    private static func make(_ root: URL, _ name: String) -> Model {
        Engine.reset(); Notices.failed = []; Toast.shown = []
        return Model(root.appendingPathComponent(name))
    }
    static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent("generated")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let previous = ["allow_send.100", "allow_send.200", AccountPrivacy.storageKey].map { ($0, UserDefaults.standard.object(forKey: $0)) }
        defer {
            for (key, value) in previous {
                if let value { UserDefaults.standard.set(value, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) }
            }
        }
        try preferences()
        try await startup()
        try await sharing(root)
        try await routing(root)
        try await refusals(root)
        try await pausedQueue(root)
        try await suspendedHandover(root)
        try await attachments(root)
        try await composer(root)
        try await quickReply(root)
        print("Allow sending: \(checks) offline production checks passed")
    }

    private static func preferences() throws {
        let suite = "pigeon-sending-" + UUID().uuidString, defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        try expect(Sending.allowed("100", defaults: defaults), "an existing install without this preference stays allowed")
        for account: String? in [nil, "", "abc", " 100", "100/../200", "１２３", String(repeating: "1", count: 33)] {
            try expect(!Sending.allowed(account, defaults: defaults) && Sending.key(account) == nil, "unknown or invalid accounts cannot send")
        }
        Sending.set(false, account: "100", defaults: defaults)
        try expect(!Sending.allowed("100", defaults: UserDefaults(suiteName: suite)!), "off survives reopening the preference store")
        try expect(Sending.allowed("200", defaults: defaults), "another account keeps its own default")
        Sending.set(true, account: "100", defaults: defaults)
        try expect(Sending.allowed("100", defaults: defaults), "on is persisted explicitly")
        Sending.set(false, account: "100", defaults: defaults)
        Sending.forget("100", defaults: defaults)
        try expect(Sending.allowed("100", defaults: defaults), "removing that account resets its send preference as on Android")
        for operation in ["text", "file", "large_emoji", "react", "edit", "forward_file", "set_active_status", "vote", "join", "new_chat"] {
            try expect(Sending.requiresPermission(operation, [:]), "direct outgoing operation is protected: " + operation)
        }
        for operation in ["info", "saved_as", "upload_progress", "cancel_upload", "unread", "opened", "pin_chat", "forward_source", "active_status"] {
            try expect(!Sending.requiresPermission(operation, [:]), "reads and local bookkeeping remain available: " + operation)
        }
        for (operation, field) in [("settle_set", "send"), ("composing", "active"), ("activity", "share")] {
            try expect(Sending.requiresPermission(operation, [field: true]) && !Sending.requiresPermission(operation, [field: false]), "stop and abort operations need no sending permission")
        }
    }

    private static func startup() async throws {
        for allowed in [false, true] {
            Engine.reset(); Sending.set(allowed, account: "100")
            Engine.answer = { question in
                try expect(question["send"] as? Bool == false, "startup cannot expose a permissive session before rechecking the saved choice")
                return ["session": 17]
            }
            let session = try await Model.startEntry(.init(id: "100"))
            try expect(session == 17 && Engine.live[17] == allowed, "every start applies the saved switch before handing its session to the model")
        }
        Engine.reset(); Sending.set(true, account: "100")
        Engine.answer = { _ in Sending.set(false, account: "100"); return ["session": 18] }
        _ = try await Model.startEntry(.init(id: "100"))
        try expect(Engine.live[18] == false, "a toggle during async start is reread before the session becomes usable")
        Engine.reset(); Engine.applyWorks = false
        Engine.answer = { _ in ["session": 19] }
        do { _ = try await Model.startEntry(.init(id: "100")); throw Failed(description: "unapplied startup was accepted") }
        catch AccountLifecycle.Failure.start {}
        try expect(Engine.queries.last?["op"] as? String == "stop", "an unacknowledged startup switch stops that session")
    }

    private static func refusals(_ root: URL) async throws {
        let model = make(root, "disabled")
        model.setSending(false)
        try expect(!model.sendingAllowed && !Sending.allowed("100") && Engine.live[1] == false, "a UI toggle persists and synchronously closes the shared session gate")
        let before = Engine.queries.count
        let forms = [Outbox.Item(thread: "11", text: "Unsent draft"),
                     .init(thread: "11", text: "👍", size: 2), .init(thread: "11", sticker: 7),
                     .init(thread: "11", copied: ["12", "sticker"]), .init(thread: "11", place: [1, 2]),
                     .init(thread: "11", file: .init(path: "/synthetic/file", name: "file", mime: "image/jpeg"))]
        for item in forms { try expect(!model.outbox.send(item), "disabled new sends are rejected before consumption") }
        try expect(!model.outbox.sendFiles([forms.last!]), "disabled file batches are rejected as a whole")
        model.outbox.react("❤️", to: .init(id: "m", thread: "11"))
        let acted = await model.outbox.act("edit", ["text": "kept"], message: "m", in: "11", failed: "failed")
        let changed = await model.change("rename", ["name": "kept"], in: "11")
        await drain(model.outbox)
        try expect(!acted && changed == .refused && model.outbox.reactions.isEmpty, "disabled reactions and account changes have no optimistic effect")
        try expect(model.outbox.items.isEmpty && Engine.queries.count == before && !Toast.shown.isEmpty, "a disabled press creates no queue row, send ID or bridge request and explains how to enable")
        do { _ = try await model.ask("forward_text", ["text": "kept"]); throw Failed(description: "direct send escaped gate") }
        catch let error as Engine.Refused { try expect(error.code == "sending_off", "direct model send paths reject explicitly") }
        _ = try await model.ask("cancel_upload", ["request": 42])
        try expect(Engine.queries.count == before + 1, "cleanup remains available while sending is off")
        model.outbox.close()
    }

    private static func sharing(_ root: URL) async throws {
        let model = make(root, "sharing")
        model.setActivitySharing(true)
        try expect(Engine.sharing[1] == true && model.activitySharing && AccountPrivacy.sharesActivity("100"), "activity is applied to the current account before the toggle returns")
        model.setSending(false)
        model.setSending(true)
        try expect(Engine.sharing[1] == true, "re-enabling a session started off reapplies the saved typing and receipt preference")
        model.setSending(false)
        model.setActivitySharing(false)
        model.setSending(true)
        try expect(Engine.sharing[1] == false, "turning receipts off while sending is disabled cannot revive an older Rust flag")
        model.setSending(false)
        model.setActivitySharing(true)
        do { _ = try await model.ask("activity", ["share": true]); throw Failed(description: "disabled activity reached Rust") }
        catch let error as Engine.Refused { try expect(error.code == "sending_off", "the saved on choice need not send anything while disabled") }
        model.setSending(true)
        try expect(Engine.sharing[1] == true, "the latest saved on choice is applied on enable even if its earlier bridge request was refused")
        let last = Array(Engine.queries.suffix(2))
        try expect((last.first?["ask"] as? Row)?["activity"] != nil && (last.last?["ask"] as? Row)?["sending"] != nil, "the activity flag is applied synchronously before the send gate opens")
        model.setActivitySharing(false)
        for operation in ["activity", "story_seen"] {
            do { _ = try await model.ask(operation, ["share": true]); throw Failed(description: "stale opt-in escaped") }
            catch let error as Engine.Refused { try expect(error.code == "activity", "a stale story or Note cannot revive sharing") }
        }
        try expect(Engine.sharing[1] == false, "an opt-out remains effective")
        model.accountBusy = true
        model.setActivitySharing(true)
        try expect(!model.activitySharing && !AccountPrivacy.sharesActivity("100"), "switching accounts prevents preference writes")
        model.outbox.close()
    }

    private static func routing(_ root: URL) async throws {
        let model = make(root, "routes"), box = model.outbox
        model.configureOutbox()
        try expect(!box.canQueueAction(in: "11"), "an unverified chat is unavailable")
        var facts: Row = ["known": true, "send_kind": 1]
        Engine.answer = { _ in facts }
        _ = try await model.ask("info", in: "11")
        let stamp = box.actionRoute?("11")
        try expect(stamp?.route == .plain && box.canQueueAction(in: "11"), "the conversation read enables the plain route")
        _ = try await model.ask("info", in: "11")
        try expect(box.actionRoute?("11") == stamp, "an unchanged read never invalidates a running check")
        model.phase = "disconnected"
        box.react("❤️", to: .init(id: "m", thread: "11"))
        for id in 20...180 { _ = try await model.ask("info", in: String(id)) }
        try expect(box.pendingActions.count == 1 && box.actionRoute?("11") == stamp && box.actionRoute?("20") == nil, "queued chats survive bounded eviction")
        model.phase = "live"
        facts["blocked"] = true
        await drain(box)
        try expect(box.pendingActions.isEmpty && Engine.sends.isEmpty && box.actionRoute?("11")?.route == .unavailable, "a new block stops the action before handoff")
        for key in ["held", "blocked", "known", "encrypted"] {
            facts = ["known": true, "send_kind": 1]
            facts[key] = key != "known"
            _ = try await model.ask("info", in: "11")
            try expect(!box.canQueueAction(in: "11"), "reject inconsistent or prohibited route " + key)
        }
        facts = ["known": true, "send_kind": 2, "encrypted": true]
        _ = try await model.ask("info", in: "11")
        try expect(box.actionRoute?("11")?.route == .encrypted && box.actionOnline?(.encrypted) == false, "encrypted chats wait for a second connection")
        model.encryption = "online"
        try expect(box.actionOnline?(.encrypted) == true, "both connections are ready")
        model.expired = true
        try expect(box.actionOnline?(.encrypted) == false, "an expired login blocks handoff")
        model.accountBusy = true
        try expect(box.actionRoute?("11") == nil, "account transitions hide routes")
        model.configureOutbox()
        model.accountBusy = false
        try expect(box.actionRoute?("11") == nil, "a replacement outbox starts without inherited facts")
        box.close()
    }

    private static func pausedQueue(_ root: URL) async throws {
        let folder = root.appendingPathComponent("paused"), model = make(root, "paused")
        model.session = nil
        let item = Outbox.Item(thread: "11", text: "Offline draft", mentions: [.init(person: "200", at: 0, length: 7)], reply: "quote")
        try expect(model.outbox.send(item), "enabled offline press is durably accepted")
        model.setSending(false); model.session = 2
        await drain(model.outbox)
        let kept = model.outbox.items[0]
        try expect(kept.state == .waiting && kept.textAttempted == false && Engine.sends.isEmpty, "turning off pauses an existing wait through reconnect")
        model.outbox.close()
        let reopened = make(root, "paused")
        reopened.sendingAllowed = Sending.allowed("100")
        await drain(reopened.outbox)
        try expect(reopened.outbox.items == [kept] && Engine.sends.isEmpty, "restart preserves the paused complete payload and identity")
        reopened.outbox.again(kept)
        try expect(reopened.outbox.items == [kept], "Retry while disabled cannot reset a saved item")
        reopened.setSending(true)
        await drain(reopened.outbox)
        try expect(Engine.sends.count == 1 && reopened.outbox.items[0].sendID == kept.sendID && reopened.outbox.items[0].reply == "quote", "explicit enable resumes the existing waiting text exactly once")
        await reopened.outbox.settle([["request": reopened.outbox.items[0].request!, "state": "confirmed"]])
        reopened.setSending(false)
        try expect(reopened.outbox.items[0].state == .sent, "turning off never mislabels a confirmed send")
        reopened.outbox.close()
        try expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent("outbox/items.json").path), "the existing queue journal is preserved")
    }

    private static func suspendedHandover(_ root: URL) async throws {
        let model = make(root, "race")
        model.session = nil
        model.outbox.send(.init(thread: "11", text: "First"))
        model.outbox.send(.init(thread: "11", text: "Second"))
        model.session = 1
        Engine.answer = { _ in model.setSending(false); return ["request": 77] }
        await drain(model.outbox)
        try expect(Engine.sends.count == 1 && model.outbox.items.map(\.state) == [.sending, .waiting], "off during a handover keeps its real outcome and blocks the next queued text")
        await model.outbox.settle([["request": 77, "state": "confirmed"]])
        try expect(model.outbox.items[0].state == .sent && model.outbox.items[1].state == .waiting, "late confirmation is still tracked while disabled")
        model.outbox.close()
        let refused = make(root, "refused-race")
        Engine.answer = { _ in refused.setSending(false); throw Engine.Refused(code: "sending_off") }
        refused.outbox.send(.init(thread: "11", text: "Awaiting permission"))
        await drain(refused.outbox)
        try expect(refused.outbox.items[0].state == .waiting && refused.outbox.items[0].textTries == 0, "a definitely unaccepted handover does not consume retry budget when the switch turns off")
        refused.outbox.close()
    }

    private static func composer(_ root: URL) async throws {
        let model = make(root, "composer"), composer = SendingComposer(model)
        composer.draft.text = "  Keep :) my words  "
        composer.draft.mentions = [.init(person: "200", at: 11, length: 2)]
        composer.draft.reply(to: .init(id: "quote", thread: "11"))
        composer.draft.save(composer.keep, "11")
        let snapshot = composer.keep.draft("11")
        model.setSending(false)
        composer.send()
        try expect(composer.draft.text == snapshot?.text && composer.draft.mentions == snapshot?.mentions && composer.draft.replying?.id == snapshot?.reply, "a disabled composer press preserves exact text, mentions and reply")
        composer.postAttachment(.init(path: "/synthetic/voice", name: "Voice", mime: "audio/mp4", voice: true))
        try expect(composer.draft.replying?.id == "quote" && composer.sentCount == 0, "a rejected attachment retains the reply and does not report success")
        composer.draft.edit(.init(id: "edit", thread: "11"))
        composer.draft.text = "Keep my edit"
        composer.send()
        try expect(composer.draft.editing?.id == "edit" && composer.draft.text == "Keep my edit", "disabled Save keeps the editing draft")
        model.sendingAllowed = true
        composer.send()
        model.setSending(false)
        await drain(model.outbox)
        try expect(composer.draft.editing?.id == "edit" && composer.draft.text == "Keep my edit" && Engine.sends.isEmpty, "a toggle between edit press and its task cannot consume the edit draft")
        model.sendingAllowed = true
        model.outbox.react("❤️", to: .init(id: "react", thread: "11"))
        model.setSending(false)
        await drain(model.outbox)
        try expect(model.outbox.pendingActions.count == 1 && model.outbox.reactions["react"] == "❤️" && Engine.sends.isEmpty, "a reaction accepted before disabling stays paused without dispatch")
        model.outbox.cancelAction(model.outbox.pendingActions[0].id)
        try expect(model.outbox.reactions.isEmpty, "cancelling the paused reaction rolls back its optimistic selection")
        composer.record(.handsFree)
        try expect(composer.recorder.started == 0, "new recordings cannot start while sending is disabled")
        composer.releaseRecording(false)
        try expect(composer.recorder.stopped == 1 && composer.recorder.released == 0 && composer.recorder.finished == 0, "a held recording switched off goes to review without transferring or deleting its file")
        model.sendingAllowed = true; model.calls.active = true
        composer.draft.stopEditing()
        composer.record(.handsFree); composer.playReview()
        try expect(composer.recorder.started == 0 && composer.recorder.played == 0, "an active call blocks recording and review playback")
        model.calls.active = false
        composer.playReview()
        try expect(composer.recorder.played == 1, "review playback remains available once a call ends")
        composer.place()
        composer.finder.answer = { model.setSending(false); return .init(latitude: 1, longitude: 2) }
        await composer.asked!.yes()
        try expect(composer.draft.replying?.id == "quote" && model.outbox.items.isEmpty, "disabling during async location lookup preserves the draft reply")
        model.outbox.close()
    }

    private static func attachments(_ root: URL) async throws {
        let model = make(root, "attachments")
        model.session = nil
        let files = (0..<2).map { index -> Outbox.Item in
            let file = OutFile(path: "/synthetic/part-\(index)", name: "Photo.jpg", mime: "image/jpeg",
                batch: .init(id: "generated-set", size: 2, index: index, joined: true))
            return .init(thread: "11", reply: "quote", file: file)
        }
        try expect(model.outbox.sendFiles(files), "an allowed batch enters the existing queue atomically")
        model.setSending(false); model.session = 1
        await drain(model.outbox)
        try expect(Engine.sends.isEmpty && model.outbox.items == files, "queued attachment payloads pause unchanged while off")
        model.setSending(true)
        await drain(model.outbox)
        let requests = model.outbox.items.compactMap(\.request)
        try expect(requests.count == 2, "re-enabling hands over the waiting attachment batch")
        model.setSending(false)
        await model.outbox.settle(requests.map { ["request": $0, "state": "held"] as Row })
        let commits = Engine.queries.filter { (($0["ask"] as? Row)?["settle_set"] as? Row)?["send"] as? Bool == true }
        try expect(commits.isEmpty, "a late held batch cannot commit while sending is off")
        await model.outbox.settle(requests.map { ["request": $0, "state": "cancelled"] as Row })
        let terminal = model.outbox.items
        model.outbox.again(terminal[0])
        try expect(model.outbox.items == terminal && terminal.allSatisfy { $0.state == .failed }, "retrying a failed photo batch while disabled preserves all payloads and outcomes")
        model.outbox.forget(terminal[0])
        try expect(model.outbox.items.count < terminal.count, "disabled sending still permits cancellation and local cleanup")
        model.outbox.close()
    }

    private static func quickReply(_ root: URL) async throws {
        let model = make(root, "reply")
        model.sendingAllowed = false
        await model.answer("11", "Typed reply", account: "100")
        await model.answer("11", nil, account: "100")
        try expect(model.connects == 0 && Engine.sends.isEmpty && model.viewed.isEmpty && model.outbox.items.isEmpty, "disabled notification reply and read actions neither connect, enqueue nor mark read")
        try expect(Notices.failed == ["11"], "a refused text reply posts an explicit unsent result")
        model.sendingAllowed = true
        model.whenConnecting = { model.setSending(false) }
        await model.answer("11", "Reply during startup", account: "100")
        try expect(Engine.sends.isEmpty && model.outbox.items.isEmpty && Notices.failed.count == 2, "notification reply rechecks permission after connecting")
        model.sendingAllowed = true
        model.whenConnecting = { model.life += 1; model.account = "200"; model.sendingAllowed = false }
        await model.answer("11", "Stale reply", account: "100")
        try expect(Notices.failed.count == 2, "an account change cannot post the old reply failure into the new account")
        model.outbox.close()
    }
}
