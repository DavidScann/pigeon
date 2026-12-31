import Foundation

/// Exercises the production Outbox.swift against a recording fake bridge, never a network or real account.
@main @MainActor enum LinkDraftOutboxTests {
    private static var checks = 0
    private static let link = "https://example.invalid/a"
    private static let bytes = Data([0xFF, 0xD8, 0xFF, 0xD9])
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () throws -> Bool, _ description: String, line: Int = #line) throws {
        checks += 1
        if try !value() { throw Failed(description: "Line \(line): \(description)") }
    }
    private static func card(_ suffix: String = "a", pictured: Bool = true) -> LinkDraft.Card {
        let url = "https://example.invalid/" + suffix
        let card = LinkDraft.Card(matched: url, page: ["url": url, "title": "Generated " + suffix, "description": "Saved with the send"])!
        return pictured ? card.pictured(.init(jpeg: bytes, width: 32, height: 24)) : card
    }

    static func main() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-link-outbox-tests-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try oldItems()
        try await sendsAndRetries(folder)
        try await restarted(folder)
        try await fallback(folder)
        print("Outgoing link outbox: \(checks) offline regression checks passed")
    }

    private static func oldItems() throws {
        let old = Outbox.Item(thread: "room", text: "older plain message", reply: "original-target")
        let data = try JSONEncoder().encode(old)
        var fields = try JSONSerialization.jsonObject(with: data) as! Row
        fields.removeValue(forKey: "link")
        let restored = try JSONDecoder().decode(Outbox.Item.self, from: JSONSerialization.data(withJSONObject: fields))
        try expect(restored.link == nil && restored.reply == "original-target" && restored.text == old.text, "older saved items decode without losing text or replies")
        let preview = Outbox.Item(thread: "room", text: link, link: card(), reply: "target")
        try expect(try JSONDecoder().decode(Outbox.Item.self, from: JSONEncoder().encode(preview)) == preview, "the production item round trip retains card and picture bytes")
    }

    private static func drain(_ outbox: Outbox) async {
        await outbox.pump()
        // Send schedules its own pump; let those already-enqueued local tasks finish as well.
        for _ in 0..<4 { await Task.yield() }
    }

    private static func sendsAndRetries(_ root: URL) async throws {
        let folder = root.appendingPathComponent("queue")
        let outbox = Outbox(), model = Model()
        outbox.model = model
        outbox.open(folder)
        let first = Outbox.Item(thread: "room", text: "see \(link)", link: card(), reply: "reply-a", replyName: "Generated", replyText: "Quoted")
        let second = Outbox.Item(thread: "room", text: "https://example.invalid/b", link: card("b", pictured: false))
        outbox.send(first)
        outbox.send(second)
        await drain(outbox)
        try expect(model.calls.count == 2 && model.calls.allSatisfy { $0.operation == "text" }, "several queued links use only the text bridge and never refetch pages")
        try expect(outbox.items.allSatisfy { $0.state == .sending }, "normal acknowledgement tracking handles links")
        let call = model.calls[0], fields = call.fields["card"] as! Row
        try expect(call.thread == "room" && call.fields["reply"] as? String == "reply-a", "the queued link keeps its chat and reply")
        try expect(fields["matched"] as? String == link && call.thumbnail == bytes && call.slow, "Rust sees the queued JPEG before it is removed")
        let path = fields["picture"] as! String
        try expect(!FileManager.default.fileExists(atPath: path), "the bridge staging file is removed after handover")
        try expect((model.calls[1].fields["card"] as? Row)?["title"] as? String == "Generated b", "another draft's card cannot overwrite the first or second queued message")
        let request = outbox.items[0].request!
        await outbox.settle([["request": request, "state": "failed"]])
        try expect(outbox.items[0].state == .failed && outbox.items[0].link == first.link, "a failed request retains the accepted preview snapshot")
        let beforeRetry = model.calls.count
        outbox.again(outbox.items[0])
        await drain(outbox)
        let retry = model.calls[beforeRetry]
        try expect(retry.operation == "text" && retry.fields["reply"] as? String == "reply-a" && retry.thumbnail == bytes, "Retry reuses the same text/reply/card without fetching")
        try expect((retry.fields["card"] as? Row)?["title"] as? String == "Generated a", "retry does not pick up a later draft card")
        let retried = outbox.items.first { $0.id == first.id }!
        try expect(retried.request != request && retried.id == first.id && retried.state == .sending, "retry retains local identity and obtains a new request")
        await outbox.settle([["request": retried.request!, "state": "confirmed"]])
        try expect(outbox.items.first { $0.id == first.id }?.state == .sent, "confirmation follows the standard send lifecycle")
        let beforeForget = model.calls.count
        outbox.forget(outbox.items.first { $0.id == second.id }!)
        for _ in 0..<3 { await Task.yield() }
        try expect(outbox.items.allSatisfy { $0.id != second.id }, "forget removes the pending link normally")
        try expect(model.calls.dropFirst(beforeForget).contains { $0.operation == "cancel_upload" }, "forget cancels a handed-over linked send")
        outbox.close()
    }

    private static func restarted(_ root: URL) async throws {
        let folder = root.appendingPathComponent("restart")
        let saved = Outbox(), offline = Model()
        offline.session = nil
        saved.model = offline
        saved.open(folder)
        let original = Outbox.Item(thread: "room", text: link, link: card(), reply: "saved-reply")
        saved.send(original)
        await drain(saved)
        try expect(offline.calls.isEmpty && saved.items[0].state == .waiting, "offline queuing does not perform any bridge or network request")
        let sendID = saved.items[0].sendID
        saved.close()
        let restored = Outbox(), model = Model()
        restored.model = model
        restored.open(folder)
        try expect(restored.items.count == 1 && restored.items[0].state == .waiting && restored.items[0].link == original.link, "restart restores the complete snapshot for automatic delivery")
        try expect(model.calls.isEmpty, "opening the outbox never sends or refetches a preview")
        try expect(sendID != nil && restored.items[0].sendID == sendID, "restart retains the original send identity")
        await drain(restored)
        try expect(model.calls.count == 1 && model.calls[0].operation == "text" && model.calls[0].thumbnail == bytes, "automatic delivery after restart reconstructs its own JPEG and sends once")
        try expect(model.calls[0].fields["reply"] as? String == "saved-reply", "restart keeps the reply target")
        restored.close()
    }

    private static func fallback(_ root: URL) async throws {
        let outbox = Outbox(), model = Model()
        outbox.model = model
        outbox.open(root.appendingPathComponent("fallback"))
        let mentions = [Keep.Mention(person: "generated-person", at: 0, length: 1)]
        outbox.send(Outbox.Item(thread: "room", text: link, mentions: mentions, link: card(), reply: "mention-reply"))
        outbox.send(Outbox.Item(thread: "room", text: "https://example.invalid/changed", link: card(), reply: "changed-reply"))
        outbox.send(Outbox.Item(thread: "room", text: "plain reply", reply: "plain-target"))
        await drain(outbox)
        try expect(model.calls.count == 3 && model.calls.allSatisfy { $0.fields["card"] == nil }, "mentions, changed text and ordinary replies all use safe plain fallback")
        try expect((model.calls[0].fields["mentions"] as? [Row])?.count == 1 && model.calls[0].fields["reply"] as? String == "mention-reply", "plain fallback preserves mentions and reply")
        try expect(model.calls[1].fields["text"] as? String == "https://example.invalid/changed" && model.calls[2].fields["reply"] as? String == "plain-target", "plain fallback preserves the exact new text and reply")
        try expect(model.calls.allSatisfy { $0.thumbnail == nil && !$0.slow }, "plain fallback stages no image")
        outbox.close()

        // Sending without a durable journal could duplicate a message after restart.
        let noFolder = Outbox(), noFolderModel = Model()
        noFolder.model = noFolderModel
        noFolder.send(Outbox.Item(thread: "room", text: link, link: card()))
        await drain(noFolder)
        try expect(noFolderModel.calls.isEmpty && noFolder.items.first?.state == .failed, "an unwritable queue cannot hand off an unjournaled link")
        noFolder.close()
    }
}
