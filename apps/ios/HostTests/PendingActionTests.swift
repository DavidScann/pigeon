import Foundation

/// Only generated payloads and temporary journals reach these production paths.
@main @MainActor enum PendingActionTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () throws -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if try !value() { throw Failed(description: "Line \(line): \(words)") }
    }
    @MainActor private final class Fixture {
        let box = Outbox(), model = Model(), folder: URL
        var now = Date(timeIntervalSince1970: 2_000_000)
        var routes: [String: PendingAction.Route] = [:]
        var revision = 0, plainOnline = false, encryptedOnline = false
        var lookups: [String] = []
        var lookup: ((String) async -> PendingAction.Route?)?
        init(_ folder: URL, live: Bool = false) {
            self.folder = folder
            model.session = live ? 1 : nil
            model.phase = live ? "live" : "starting"
            (plainOnline, encryptedOnline) = (live, live)
            box.model = model
            box.actionClock = { [weak self] in self?.now ?? Date() }
            box.actionRoute = { [weak self] thread in self.map { .init(route: $0.route(thread), revision: $0.revision) } }
            box.checkActionRoute = { [weak self] thread in
                guard let self else { return nil }
                self.lookups.append(thread)
                if let lookup = self.lookup { return await lookup(thread) }
                return self.route(thread)
            }
            box.actionOnline = { [weak self] route in
                guard let self else { return false }
                return route == .plain ? self.plainOnline : route == .encrypted && self.encryptedOnline
            }
            box.open(folder)
        }
        func route(_ thread: String) -> PendingAction.Route { routes[thread] ?? (thread.hasPrefix("sealed") ? .encrypted : .plain) }
        func connect(_ session: Int = 1) { model.session = session; model.phase = "live"; plainOnline = true; encryptedOnline = true }
        var sent: [Model.Call] { model.calls.filter { ["react", "edit", "unsend", "bump", "listed_sticker", "copy_sticker", "location", "text", "file"].contains($0.operation) } }
        var requests: [Row] {
            model.calls.enumerated().filter { ["react", "edit", "unsend", "bump", "listed_sticker", "copy_sticker", "location", "text", "file"].contains($0.element.operation) }
                .map { ["request": $0.offset + 101, "state": "confirmed"] }
        }
        func journal() throws -> [Outbox.Item] {
            try JSONDecoder().decode([Outbox.Item].self, from: Data(contentsOf: folder.appendingPathComponent("outbox/items.json")))
        }
    }
    private static func drain(_ box: Outbox) async {
        for _ in 0..<24 { await box.pump(); await Task.yield() }
    }
    private static func edit(_ box: Outbox, _ message: String = "m", thread: String = "plain") async -> Bool {
        await box.act("edit", ["message": message, "text": "Synthetic edit"], message: message, in: thread, failed: "Synthetic failure")
    }
    static func main() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-pending-action-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try await forms(root.appendingPathComponent("forms"))
        try await ordering(root.appendingPathComponent("ordering"))
        try await cancellationAndExpiry(root.appendingPathComponent("expiry"))
        try await expiryWakeup(root.appendingPathComponent("wakeup"))
        try await routeChecks(root.appendingPathComponent("checks"))
        try await lifetimes(root.appendingPathComponent("lifetime"))
        try await readiness(root.appendingPathComponent("readiness"))
        try await outcomes(root.appendingPathComponent("outcomes"))
        try await bounds(root.appendingPathComponent("bounds"))
        try await routesAndPersistence(root.appendingPathComponent("routes"))
        print("Pending actions: \(checks) offline production regression checks passed")
    }
    private static func forms(_ folder: URL) async throws {
        let f = Fixture(folder), box = f.box
        box.react("❤️", to: .init(id: "reaction", thread: "plain"))
        let edited = await edit(box, "edited")
        let unsent = await box.act("unsend", ["message": "unsent"], message: "unsent", in: "plain", failed: "Unsend failed")
        let bumped = await box.act("bump", ["message": "bumped"], message: "bumped", in: "sealed-bump", failed: "Bump failed")
        try expect(edited && unsent && bumped, "changes can be accepted while the connection starts")
        try expect(box.send(.init(thread: "stickers", reply: "quote-a", sticker: 17)), "a listed sticker can wait")
        try expect(box.send(.init(thread: "copied", reply: "quote-b", copied: ["source", "original"])), "a copied sticker can wait")
        try expect(box.send(.init(thread: "sealed-location", reply: "quote-c", place: [1.25, 2.5])), "a location can wait")
        try expect(box.pendingActions.count == 7 && box.busy && f.sent.isEmpty, "all payloads wait without a bridge request")
        try expect(try f.journal().isEmpty, "queued actions and row payloads never enter the durable journal")
        f.now.addTimeInterval(120); await drain(box)
        try expect(box.pendingActions.count == 7 && box.items.allSatisfy { $0.state == .waiting }, "pending rows survive the old attachment timeout")
        f.connect()
        for _ in 0..<4 { await drain(box); await box.settle(f.requests) }
        try expect(f.sent.count == 7 && box.pendingActions.isEmpty, "each action is handed over once")
        try expect(f.sent.first { $0.operation == "react" }?.fields["emoji"] as? String == "❤️", "reaction payload is exact")
        try expect(f.sent.first { $0.operation == "copy_sticker" }?.fields["message"] as? String == "original", "source sticker and reply identities stay separate")
        try expect(f.sent.first { $0.operation == "copy_sticker" }?.fields["reply"] as? String == "quote-b", "copied reply is preserved")
        try expect(f.sent.first { $0.operation == "location" }?.fields["latitude"] as? Double == 1.25, "coordinates are preserved")
        try expect(f.sent.allSatisfy { $0.fields["send_id"] == nil && JSONSerialization.isValidJSONObject($0.fields) }, "actions never borrow text identities")
        box.close()
    }
    private static func ordering(_ folder: URL) async throws {
        let f = Fixture(folder), box = f.box
        box.send(.init(thread: "plain", text: "Before"))
        let accepted = await edit(box), duplicate = await edit(box)
        try expect(accepted && !duplicate && box.changing("m", in: "plain"), "a waiting change reserves its message")
        box.send(.init(thread: "plain", sticker: 17))
        box.send(.init(thread: "plain", text: "After"))
        let other = await edit(box, "m", thread: "other")
        try expect(other, "duplicate guards are scoped to a chat")
        f.connect(); await drain(box)
        try expect(f.sent.filter { $0.thread == "plain" }.map(\.operation) == ["text"], "an action cannot pass earlier durable text")
        try expect(f.sent.contains { $0.thread == "other" && $0.operation == "edit" }, "unrelated chats progress independently")
        await box.settle(f.requests); await drain(box)
        try expect(f.sent.filter { $0.thread == "plain" }.map(\.operation) == ["text", "edit"], "an edit precedes later rows")
        try expect(box.changing("m", in: "plain"), "handover reserves a change through confirmation")
        await box.settle(f.requests); await drain(box)
        try expect(f.sent.filter { $0.thread == "plain" }.map(\.operation) == ["text", "edit", "listed_sticker", "text"], "later text follows the action")
        try expect(!box.changing("m", in: "plain"), "a terminal edit releases its reservation")
        box.react("👍", to: .init(id: "twice", thread: "tap")); box.react("❤️", to: .init(id: "twice", thread: "tap"))
        try expect(box.waitingActions(in: "tap").count == 1 && box.reactions["twice"] == "👍", "repeated taps preserve the accepted reaction")
        box.close()
    }
    private static func cancellationAndExpiry(_ folder: URL) async throws {
        let f = Fixture(folder), box = f.box
        box.react("👍", to: .init(id: "cancelled", thread: "plain"))
        let id = box.pendingActions[0].id
        try expect(box.cancelAction(id) && !box.cancelAction(id) && box.reactions.isEmpty, "Cancel removes a reaction once and rolls back optimism")
        box.send(.init(thread: "plain", sticker: 17)); box.forget(box.items[0])
        try expect(box.pendingActions.isEmpty && box.items.isEmpty, "the existing row removal cancels its action")
        box.react("❤️", to: .init(id: "expired", thread: "plain")); box.send(.init(thread: "sealed", place: [0, 0]))
        f.model.sendingAllowed = false; f.now.addTimeInterval(86_400); await drain(box)
        try expect(box.pendingActions.isEmpty && box.reactions.isEmpty && box.items[0].state == .failed, "expiry runs without a session and with sending off")
        try expect(f.sent.isEmpty && !box.busy, "expired actions stop automatic work")
        f.model.sendingAllowed = true; _ = await edit(box, "clock"); f.now.addTimeInterval(-1); await drain(box)
        try expect(box.pendingActions.isEmpty, "clock rollback cannot extend automatic permission")
        box.close()
    }
    private static func routeChecks(_ folder: URL) async throws {
        let f = Fixture(folder, live: true), box = f.box
        var callbacks: [CheckedContinuation<PendingAction.Route?, Never>] = []
        f.lookup = { _ in await withCheckedContinuation { callbacks.append($0) } }
        _ = await edit(box); await drain(box)
        try expect(callbacks.count == 1 && f.sent.isEmpty, "dispatch awaits a fresh route check")
        f.now.addTimeInterval(5); await drain(box)
        try expect(callbacks.count == 2, "a five-second check lease allows takeover")
        callbacks.removeFirst().resume(returning: .plain); await drain(box)
        try expect(f.sent.isEmpty, "an expired callback cannot send")
        f.revision += 1; callbacks.removeFirst().resume(returning: .plain); await drain(box)
        try expect(f.sent.isEmpty && callbacks.count == 1, "route revisions invalidate stale checks")
        f.model.sendingAllowed = false; callbacks.removeFirst().resume(returning: .plain); await drain(box)
        try expect(f.sent.isEmpty && box.pendingActions.count == 1, "sending off during preflight pauses the action")
        f.model.sendingAllowed = true; await drain(box)
        try expect(callbacks.count == 1, "reenabling requires a fresh check")
        try expect(box.cancelAction(box.pendingActions[0].id), "Cancel works during a route check")
        callbacks.removeFirst().resume(returning: .plain); await drain(box)
        try expect(f.sent.isEmpty && !box.busy, "a cancelled callback cannot resurrect an action")
        _ = await edit(box, "changed"); await drain(box); callbacks.removeFirst().resume(returning: .encrypted); await drain(box)
        try expect(box.pendingActions.isEmpty && f.sent.isEmpty, "a different fresh route refuses the original action")
        _ = await edit(box, "expiry"); await drain(box); f.now.addTimeInterval(86_400)
        callbacks.removeFirst().resume(returning: .plain); await drain(box)
        try expect(box.pendingActions.isEmpty && f.sent.isEmpty, "expiry is checked again after a suspended lookup")
        box.close()
    }
    private static func expiryWakeup(_ folder: URL) async throws {
        let f = Fixture(folder), box = f.box
        var wakeups: [CheckedContinuation<Void, Error>] = []
        box.actionSleep = { _ in try await withCheckedThrowingContinuation { wakeups.append($0) } }
        _ = await edit(box, "first"); _ = await edit(box, "second")
        await drain(box)
        try expect(wakeups.count == 1, "one expiry wakeup serves all pending actions without a session")
        f.now.addTimeInterval(86_400)
        wakeups.removeFirst().resume()
        for _ in 0..<40 { await Task.yield() }
        try expect(box.pendingActions.isEmpty && !box.busy && f.sent.isEmpty, "the wakeup expires work without an external watcher tick")
        _ = await edit(box, "closed"); await drain(box)
        try expect(wakeups.count == 1, "a new queue receives one new bounded wakeup")
        box.close(); wakeups.removeFirst().resume()
        for _ in 0..<40 { await Task.yield() }
        try expect(box.pendingActions.isEmpty && !box.busy, "closing invalidates a sleeping expiry callback")
    }
    private static func lifetimes(_ folder: URL) async throws {
        let f = Fixture(folder, live: true), box = f.box
        var callback: CheckedContinuation<PendingAction.Route?, Never>?
        f.lookup = { _ in await withCheckedContinuation { callback = $0 } }
        _ = await edit(box); await drain(box)
        f.model.session = 2; callback!.resume(returning: .plain); callback = nil
        for _ in 0..<40 { await Task.yield() }
        try expect(f.sent.isEmpty && box.pendingActions.count == 1, "a route check cannot cross session replacement")
        box.lost(); f.model.sendingAllowed = true; await drain(box)
        let old = callback!
        box.open(folder.appendingPathComponent("other-account")); old.resume(returning: .plain); callback = nil; await drain(box)
        try expect(f.sent.isEmpty && box.pendingActions.isEmpty && !box.busy, "an old account callback cannot enter a reopened outbox")
        f.lookup = nil
        var handed: CheckedContinuation<Row, Error>?
        f.model.answer = { _ in try await withCheckedThrowingContinuation { handed = $0 } }
        _ = await edit(box, "handed"); await drain(box)
        try expect(f.sent.count == 1 && box.pendingActions.isEmpty && box.busy, "waiting permission is removed before bridge suspension")
        let duplicate = await edit(box, "handed")
        try expect(!duplicate && f.sent.count == 1, "a suspended handover still reserves its message")
        box.lost(); handed!.resume(returning: ["request": 777]); handed = nil; f.model.answer = nil; await drain(box)
        try expect(f.sent.count == 1 && !box.busy, "a lost uncertain handover is never replayed or rebound")
        box.close()
    }
    private static func readiness(_ folder: URL) async throws {
        let f = Fixture(folder, live: true), box = f.box
        f.encryptedOnline = false
        let bumped = await box.act("bump", ["message": "encrypted"], message: "encrypted", in: "sealed", failed: "Bump failed")
        let edited = await edit(box)
        await drain(box)
        try expect(bumped && edited && f.sent.map(\.operation) == ["edit"] && box.pendingActions.count == 1, "encrypted readiness is independent of the plain connection")
        f.encryptedOnline = true; await drain(box)
        try expect(f.sent.map(\.operation) == ["edit", "bump"] && f.sent.last?.thread == "sealed", "encryption readiness dispatches only the captured route")
        await box.settle(f.requests)
        f.lookup = { _ in nil }
        _ = await edit(box, "lookup"); await drain(box)
        try expect(f.sent.count == 2 && box.pendingActions.count == 1, "transient lookup failure keeps first-dispatch permission")
        f.lookup = nil; await drain(box)
        try expect(f.sent.count == 3 && box.pendingActions.isEmpty, "a later successful lookup can dispatch once")
        await box.settle(f.requests)
        let route = box.actionRoute
        box.actionRoute = nil
        let rejected = await edit(box, "unchecked")
        try expect(!rejected && Toast.shown.last?.contains("Reopen") == true, "unknown admission routes fail with an actionable explanation")
        box.actionRoute = route
        _ = await edit(box, "duplicate")
        let duplicate = await edit(box, "duplicate")
        try expect(!duplicate && Toast.shown.last?.contains("already waiting or sending") == true, "duplicate changes explain the outstanding request")
        box.close()
        let disk = Fixture(folder.appendingPathComponent("disk"))
        disk.box.send(.init(thread: "plain", sticker: 17))
        let journal = disk.folder.appendingPathComponent("outbox/items.json")
        try FileManager.default.removeItem(at: journal)
        try FileManager.default.createDirectory(at: journal, withIntermediateDirectories: false)
        disk.connect(); await drain(disk.box)
        try expect(disk.sent.isEmpty && disk.box.pendingActions.isEmpty && disk.box.items[0].state == .failed, "an unjournaled row cannot cross the bridge")
        disk.box.close()
    }
    private static func outcomes(_ folder: URL) async throws {
        for code in ["answer", "no_account", "internal", "malformed", "zero"] {
            let f = Fixture(folder.appendingPathComponent(code), live: true), box = f.box
            f.model.answer = { _ in
                if code == "malformed" { return [:] }; if code == "zero" { return ["request": 0] }
                throw Engine.Refused(code: code)
            }
            box.send(.init(thread: "plain", sticker: 17)); await drain(box); await drain(box)
            try expect(f.sent.count == 1 && box.pendingActions.isEmpty && box.items[0].state == .unsure, "ambiguous handovers never retry: \(code)")
            box.close(); box.open(f.folder); await drain(box)
            try expect(f.sent.count == 1 && box.items[0].state == .unsure, "restart preserves action uncertainty: \(code)")
            box.close()
        }
        let f = Fixture(folder.appendingPathComponent("safe"), live: true), box = f.box
        f.model.answer = { _ in f.model.sendingAllowed = false; throw Engine.Refused(code: "sending_off") }
        _ = await edit(box); await drain(box)
        try expect(box.pendingActions.count == 1 && f.sent.count == 1, "a proven preaccept refusal may resume when enabled")
        f.model.answer = nil; f.model.sendingAllowed = true; await drain(box)
        try expect(box.pendingActions.isEmpty && f.sent.count == 2, "the first accepted dispatch follows safe preaccept refusal")
        await box.settle([["request": 102, "state": "not_sent", "reason": "not_connected"]]); await drain(box)
        try expect(f.sent.count == 2 && !box.busy, "a not-sent receipt after dispatch cannot replay an action")
        f.model.answer = { _ in await box.settle([["request": 999, "state": "confirmed"]]); return ["request": 999] }
        _ = await edit(box, "fast-receipt"); await drain(box)
        try expect(!box.changing("fast-receipt", in: "plain") && !box.busy, "a receipt before the bridge answer still settles")
        box.close()
        let receipts = Fixture(folder.appendingPathComponent("uncertain-receipts"), live: true)
        receipts.box.send(.init(thread: "plain", sticker: 17)); await drain(receipts.box)
        let request = receipts.box.items[0].request!
        await receipts.box.settle([["request": request, "state": "failed", "reason": "unconfirmed"]]); await drain(receipts.box)
        try expect(receipts.box.items[0].state == .unsure && receipts.sent.count == 1, "an uncertain failed receipt cannot offer an ordinary action retry")
        receipts.box.react("❤️", to: .init(id: "unknown", thread: "plain")); await drain(receipts.box)
        let reaction = receipts.model.calls.count + 100
        await receipts.box.settle([["request": reaction, "state": "failed", "reason": "session_ended"]]); await drain(receipts.box)
        try expect(receipts.box.reactions.isEmpty && Toast.shown.last?.contains("may or may not") == true, "uncertain rowless changes roll back optimism and explain uncertainty")
        try expect(receipts.sent.count == 2 && !receipts.box.busy, "uncertain receipts never create another automatic action")
        receipts.box.close()
    }
    private static func bounds(_ folder: URL) async throws {
        let f = Fixture(folder), box = f.box
        for index in 0..<50 { let accepted = await edit(box, "m-\(index)", thread: "chat-\(index)"); try expect(accepted, "bounded slot \(index)") }
        let overflow = await edit(box, "overflow", thread: "elsewhere")
        try expect(!overflow && box.pendingActions.count == 50 && !box.canQueueAction(in: "elsewhere"), "capacity is bounded per account across chats")
        for action in box.pendingActions { box.cancelAction(action.id) }
        for index in 0..<49 { box.send(.init(thread: "text", text: "Synthetic \(index)")) }
        try expect(box.send(.init(thread: "sticker", sticker: 17)), "an action uses the last shared slot")
        let full = await edit(box, "full")
        try expect(!full && box.waitingCount == 50, "durable texts and action rows share capacity without double counting")
        box.close()
        let live = Fixture(folder.appendingPathComponent("jobs"), live: true)
        for index in 0..<17 { _ = await edit(live.box, "m", thread: "chat-\(index)") }
        await drain(live.box)
        try expect(live.sent.count == 16 && live.box.pendingActions.count == 1, "the session holds at most sixteen accepted requests")
        await live.box.settle(live.requests); await drain(live.box)
        try expect(live.sent.count == 17 && live.box.pendingActions.isEmpty, "a receipt releases capacity")
        live.box.close()
        let same = Fixture(folder.appendingPathComponent("live-chat"), live: true)
        for index in 0..<16 { _ = await edit(same.box, "m-\(index)") }
        await drain(same.box)
        try expect(same.sent.count == 16 && same.box.pendingActions.isEmpty, "live changes to different messages retain concurrent request capacity")
        same.box.close()
    }
    private static func routesAndPersistence(_ folder: URL) async throws {
        let f = Fixture(folder), box = f.box
        try expect(!box.send(.init(thread: "sealed", sticker: 17)), "catalog stickers require the bridge's plain route")
        try expect(!box.send(.init(thread: "sealed", copied: ["source", "m"])), "copied catalog stickers cannot switch routes")
        try expect(!box.send(.init(thread: "plain", place: [1, 2])), "locations require encryption")
        let badBump = await box.act("bump", ["message": "m"], message: "m", in: "plain", failed: "Bump failed")
        try expect(!badBump, "bumps require encryption")
        try expect(!box.send(.init(thread: "sealed", place: [.nan, 1])) && !box.send(.init(thread: "sealed", place: [91, 0])), "invalid coordinates cannot queue")
        try expect(!box.send(.init(thread: "plain", copied: ["source"])) && !box.send(.init(thread: "plain", sticker: -1)), "malformed stickers cannot fall through to text")
        box.react("👍", to: .init(id: "before-lost", thread: "plain")); box.lost()
        try expect(box.pendingActions.count == 1 && box.reactions["before-lost"] == "👍", "disconnect preserves never-dispatched reactions")
        box.send(.init(thread: "text", text: "Durable")); box.send(.init(thread: "plain", reply: "captured", sticker: 17))
        let kept = try f.journal()
        try expect(kept.count == 1 && kept[0].isText, "only durable messages survive restart")
        box.close(); box.open(folder)
        try expect(box.pendingActions.isEmpty && box.items.count == 1 && box.items[0].text == "Durable", "pending actions never resurrect")
        box.forget(box.items[0]); f.connect()
        box.send(.init(thread: "sealed", file: .init(path: "/synthetic/sticker.webp", name: "Sticker.webp", mime: "image/webp", sticker: true)))
        await drain(box)
        try expect(f.sent.last?.operation == "file" && (f.sent.last?.fields["file"] as? Row)?["sticker"] as? Bool == true, "encrypted sticker uploads keep their existing route")
        box.close()
    }
}
