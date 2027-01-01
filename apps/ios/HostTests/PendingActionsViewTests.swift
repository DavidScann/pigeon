import Foundation

/// Production queue presentation and stale-cancellation checks with generated actions only.
@main @MainActor enum PendingActionsViewTests {
    private static var checks = 0
    private struct Failure: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failure(description: "Line \(line): \(words)") }
    }

    static func main() async throws {
        try scopes()
        try presentation()
        try await cancellation()
        print("Pending action views: \(checks) production presentation and cancellation checks passed")
    }

    private static func scopes() throws {
        let context = UUID(), scope = PendingActionsViewScope(generation: 3, context: context)
        try expect(scope.allows(generation: 3, context: context, signedIn: true, switching: false, hidden: false), "current account can inspect and cancel its queue")
        try expect(!scope.allows(generation: 4, context: context, signedIn: true, switching: false, hidden: false), "a switch away and back invalidates an old control")
        try expect(!scope.allows(generation: 3, context: UUID(), signedIn: true, switching: false, hidden: false), "reopening an outbox invalidates an old control")
        try expect(!scope.allows(generation: 3, context: context, signedIn: false, switching: false, hidden: false), "signed-out content stays unavailable")
        try expect(!scope.allows(generation: 3, context: context, signedIn: true, switching: true, hidden: false), "switching hides the queue")
        try expect(!scope.allows(generation: 3, context: context, signedIn: true, switching: false, hidden: true), "the app lock hides the queue and prevents cancellation")
    }

    private static func action(_ payload: PendingAction.Payload, order: Int, thread: String = "visible", row: UUID? = nil) -> PendingAction {
        .init(id: UUID(), thread: thread, route: .plain, at: Date(timeIntervalSince1970: 1_800_000_000), payload: payload,
              rowID: row, failed: "Synthetic failure", order: order, waited: true)
    }

    private static func presentation() throws {
        let edited = action(.edit(message: "message", text: "Generated replacement text"), order: 1)
        let removed = action(.reaction(message: "another-message", emoji: ""), order: 2, thread: "unavailable")
        let sticker = action(.sticker(17, reply: nil), order: 3, row: UUID())
        let location = action(.location(latitude: 1, longitude: 2, reply: nil), order: 4, thread: "unavailable", row: UUID())
        let all = [location, sticker, removed, edited]
        let groups = PendingActionsViewState.groups(all)
        try expect(groups.map(\.id) == ["visible", "unavailable"], "the global list keeps inaccessible chats in original queue order")
        try expect(groups[0].actions.map(\.id) == [edited.id, sticker.id], "each chat keeps its action order")
        try expect(groups[1].actions.map(\.id) == [removed.id, location.id], "missing chat metadata cannot hide a cancellable action")
        try expect(groups.flatMap(\.actions).count == all.count, "the global list includes attachments and message changes once each")
        let changes = PendingActionsViewState.changes(all)
        try expect(Set(changes.map(\.id)) == Set([removed.id, edited.id]), "the chat status omits attachments already represented by pending rows")
        try expect(PendingActionsViewState.detail(edited) == "Generated replacement text", "the queued edit can be distinguished by its replacement text")
        try expect(PendingActionsViewState.label(removed) == "Reaction removal", "taking a reaction back is not labelled as adding one")
        try expect(PendingActionsViewState.label(action(.reaction(message: "m", emoji: "❤️"), order: 5)).contains("❤️"), "a queued reaction identifies the chosen emoji")
        for payload in [PendingAction.Payload.unsend(message: "m"), .bump(message: "m"), .copiedSticker(source: "other", message: "m", reply: nil)] {
            let item = action(payload, order: 6)
            try expect(!PendingActionsViewState.label(item).isEmpty && !PendingActionsViewState.detail(item).isEmpty && !PendingActionsViewState.icon(item).isEmpty, "each action has a readable description and an icon")
        }
        try expect(PendingActionsViewState.status(sendingAllowed: true) == "Waiting to send", "waiting attachments do not claim to be sending")
        try expect(PendingActionsViewState.status(sendingAllowed: false).contains("sending is off"), "paused queues explain the sending preference")
        try expect(PendingActionsViewState.lifetime.contains("24 hours") && PendingActionsViewState.lifetime.contains("memory") && PendingActionsViewState.lifetime.contains("changing accounts"), "the queue explains its transient lifetime and expiry")
    }

    private static func drain(_ box: Outbox) async { for _ in 0..<40 { await box.pump(); await Task.yield() } }

    private static func cancellation() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-pending-actions-view-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let box = Outbox(), model = Model()
        var online = false
        box.model = model
        model.session = nil
        box.actionRoute = { _ in .init(route: .plain, revision: 0) }
        box.checkActionRoute = { _ in .plain }
        box.actionOnline = { _ in online }
        box.open(folder)
        defer { box.close() }
        box.react("❤️", to: .init(id: "generated-message", thread: "not-in-chat-list"))
        try expect(box.pendingActions.count == 1, "an offline reaction is available to the global queue")
        let oldReaction = box.pendingActions[0]
        model.sendingAllowed = false
        try expect(!box.canQueueAction(in: oldReaction.thread) && box.cancelAction(oldReaction.id), "sending off prevents new actions but still permits cancellation")
        try expect(box.pendingActions.isEmpty && box.reactions.isEmpty, "cancelling from the queue clears the reaction preview")
        model.sendingAllowed = true
        try expect(box.send(.init(thread: "not-in-chat-list", sticker: 17)), "a queued sticker has one outgoing row")
        let oldSticker = box.pendingActions[0], row = box.items[0]
        try expect(PendingActionsViewState.changes(box.waitingActions(in: row.thread)).isEmpty, "sticker rows do not also create a chat change bar")
        try expect(box.cancelAction(oldSticker.id) && box.items.isEmpty, "queue cancellation removes the sticker row too")

        try expect(box.send(.init(thread: "not-in-chat-list", sticker: 17)), "another sticker can wait")
        let handing = box.pendingActions[0], sendingRow = box.items[0].id
        var reply: CheckedContinuation<Row, Never>?
        model.answer = { _ in await withCheckedContinuation { reply = $0 } }
        model.session = 1
        online = true
        await drain(box)
        try expect(reply != nil && box.pendingActions.isEmpty, "the queue removes an action before the bridge handoff completes")
        try expect(!box.cancelAction(handing.id), "a stale queue button cannot cancel after handoff")
        try expect(box.items.first { $0.id == sendingRow }?.state == .sending, "failed stale cancellation keeps the sending row visible")
        try expect(!box.cancelAction(oldSticker.id) && !box.cancelAction(oldReaction.id), "old controls cannot target a newer action")
        let callback = reply
        reply = nil
        model.answer = nil
        callback?.resume(returning: ["request": 501])
        await drain(box)
        try expect(box.items.first { $0.id == sendingRow }?.request == 501, "the original handoff continues through stale cancellation")
        let scope = PendingActionsViewScope(generation: 1, context: box.fileContext)
        box.close(); box.open(folder)
        try expect(!scope.allows(generation: 1, context: box.fileContext, signedIn: true, switching: false, hidden: false), "reopening invalidates the presentation even for the same account")
    }
}
