import Foundation

/// Synthetic selection, bridge, persistence, and cancellation races against the production Swift code.
@main @MainActor enum PhotoBatchTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ yes: @autoclosure () throws -> Bool, _ why: String, line: Int = #line) throws {
        checks += 1
        if try !yes() { throw Failed(description: "PhotoBatchTests.swift:\(line): \(why)") }
    }
    @MainActor private final class Gate {
        var continuation: CheckedContinuation<Void, Never>?
        func wait() async { await withCheckedContinuation { continuation = $0 } }
        func release() { continuation?.resume(); continuation = nil }
    }
    private static func until(_ yes: () -> Bool) async throws {
        for _ in 0..<1_000 { if yes() { return }; await Task.yield() }
        try expect(yes(), "the expected local suspension was reached")
    }
    private static func drain(_ box: Outbox) async {
        await box.pump()
        for _ in 0..<12 { await Task.yield() }
    }
    private static func file(_ name: String, mime: String = "image/jpeg", gif: Bool = false) -> OutFile {
        OutFile(path: "/synthetic/" + name, name: name, mime: mime, width: 320, height: 240, gif: gif)
    }
    private static func sources(_ count: Int) -> [URL] { (0..<count).map { URL(fileURLWithPath: "/synthetic/p\($0).jpg") } }
    private static func box(_ root: URL, _ name: String) -> (Outbox, Model) {
        let box = Outbox(), model = Model()
        box.open(root.appendingPathComponent(name))
        box.model = model
        return (box, model)
    }
    private static func items(_ count: Int, caption: String = "", encrypted: Bool = false, reply: String? = nil) -> [Outbox.Item] {
        PhotoBatch.plan((0..<count).map { file("p\($0).jpg") }, caption: caption, encrypted: encrypted, replying: reply != nil).files.map {
            Outbox.Item(thread: "room", reply: reply, replyName: reply == nil ? nil : "Snapshot name", replyText: reply == nil ? nil : "Snapshot quote", file: $0)
        }
    }
    private static func row(_ request: Int, _ state: String) -> Row { ["request": request, "state": state] }

    static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent("synthetic")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try planning()
        try legacy()
        try await selection(root)
        try await interrupted(root)
        try await successful(root)
        try await failed(root)
        try await cancelled(root)
        try await unsubmittedCancellation(root)
        try await handoffCancellation(root)
        try await uncertainHandover(root)
        try await restarted(root)
        try await settleRefusal(root)
        print("PASS \(checks) outgoing photo batch assertions (Swift 5, production code, no accounts or network)")
    }

    private static func planning() throws {
        let mixed = [file("first.jpg"), file("a.pdf", mime: "application/pdf"), file("loop.gif", mime: "image/gif"),
                     file("clip.mp4", mime: "video/mp4"), file("converted.mp4", mime: "video/mp4", gif: true)]
        let plain = PhotoBatch.plan(mixed, caption: "  caption\n", encrypted: false, replying: true)
        try expect(plain.files.map(\.name) == mixed.map(\.name), "mixed files keep their picked order")
        try expect(plain.files.map { $0.batch?.index } == [0, nil, 1, 2, 3], "only pictured members consume set indexes, including GIFs")
        try expect(plain.files[0].caption == "caption" && plain.text.isEmpty, "the first eligible picture carries the trimmed caption")
        try expect(plain.files[0].batch?.size == 4 && plain.files[0].batch?.joined == true, "a plain set joins all pictured members even with a caption/reply")
        try expect(Set(plain.files.compactMap { $0.batch?.id }).count == 1, "every member shares one identity")
        try expect(plain.files[2].mime == "image/gif" && !plain.files[2].gif && plain.files[4].gif, "native and converted GIF encodings are preserved")
        let encrypted = PhotoBatch.plan(mixed, caption: "caption", encrypted: true, replying: false)
        try expect(encrypted.files.map { $0.batch?.index } == [nil, nil, 0, 1, 2], "encrypted captioned first picture stands alone, matching Android")
        try expect(encrypted.files[2].batch?.size == 3 && encrypted.files[2].batch?.joined == false, "encrypted members are separate ordered messages")
        let reply = PhotoBatch.plan([file("a"), file("b"), file("c")], caption: "", encrypted: true, replying: true)
        try expect(reply.files.map { $0.batch?.index } == [nil, 0, 1], "encrypted reply follows the same first-item exclusion")
        try expect(items(2, encrypted: true, reply: "target").allSatisfy { $0.file?.batch == nil }, "a lone remaining encrypted member is never an invalid size-one set")
        try expect(PhotoBatch.plan([file("one")], caption: "", encrypted: false, replying: false).files[0].batch == nil, "one photo needs no metadata")
        let document = PhotoBatch.plan(mixed, caption: "as files", encrypted: false, replying: false, asFiles: true)
        try expect(document.files.allSatisfy { $0.batch == nil && $0.caption.isEmpty } && document.text == "as files", "send-as-file never joins photos or consumes the caption")
        let once = PhotoBatch.plan([file("one")], caption: "separate", encrypted: true, replying: false, once: true)
        try expect(once.files[0].once && once.files[0].batch == nil && once.files[0].caption.isEmpty && once.text == "separate", "view-once bytes remain caption-free and ungrouped")
        for gif in [file("native.gif", mime: "image/gif"), file("encoded.mp4", mime: "video/mp4", gif: true)] {
            try expect(!PhotoBatch.plan([gif], caption: "", encrypted: true, replying: false, once: true).files[0].once, "neither GIF representation becomes view-once")
        }
        let many = PhotoBatch.plan((0..<1_002).map { file("p\($0)") }, caption: "", encrypted: false, replying: false)
        try expect(many.files[0].batch?.size == 1_000 && many.files[1_000].batch?.size == 2 && many.files[1_001].batch?.index == 1, "large selections obey the bridge's bounded set size")
        try expect(many.files[0].batch?.id != many.files[1_000].batch?.id, "bounded chunks have distinct set IDs")
    }

    private static func legacy() throws {
        let original = items(2, caption: "persisted", reply: "target")[0]
        let encoded = try JSONEncoder().encode(original)
        try expect(try JSONDecoder().decode(Outbox.Item.self, from: encoded) == original, "file batch metadata, caption, dimensions, and quote round-trip")
        var old = try JSONSerialization.jsonObject(with: JSONEncoder().encode(original.file!)) as! Row
        old.removeValue(forKey: "batch")
        let restored = try JSONDecoder().decode(OutFile.self, from: JSONSerialization.data(withJSONObject: old))
        try expect(restored.batch == nil && restored.caption == "persisted", "older queued files decode with no batch")
    }

    private static func selection(_ root: URL) async throws {
        let (box, model) = box(root, "selection")
        let target = AttachmentReply(thread: "room", id: "original", name: "Name", text: "Quoted", selection: UUID())
        let sheet = PhotoBatchSheet(box, files: sources(3), encrypted: true, reply: target)
        sheet.caption = " picture caption "; sheet.hd = true
        var seen: [String] = [], consumed: [AttachmentReply?] = []
        Maker.make = { source, encrypted, hd, asFile, place in
            try expect(encrypted && hd && !asFile, "preparation always uses the send-time options")
            sheet.reply = AttachmentReply(thread: "room", id: "later", name: nil, text: nil, selection: UUID())
            sheet.caption = "new caption"; sheet.hd = false; sheet.asFiles = true; sheet.files = []
            let destination = place("jpg")!
            try Data([1]).write(to: destination)
            seen.append(source.lastPathComponent)
            await Task.yield()
            return OutFile(path: destination.path, name: source.lastPathComponent, mime: "image/jpeg")
        }
        sheet.sent = { consumed.append($0) }
        sheet.send()
        await sheet.sending?.value
        Maker.make = nil
        try expect(seen == ["p0.jpg", "p1.jpg", "p2.jpg"], "selection iteration survives a view refresh and retains picked order")
        try expect(box.items.count == 3 && box.items[0].reply == target.id && box.items[0].replyName == target.name && box.items[0].replyText == target.text, "the first queued file keeps the original reply snapshot")
        try expect(box.items.dropFirst().allSatisfy { $0.reply == nil }, "the remaining batch does not reuse its consumed reply")
        try expect(box.items.map { $0.file!.caption } == ["picture caption", "", ""], "a view refresh cannot change the accepted caption")
        try expect(box.items.map { $0.file?.batch?.index } == [nil, 0, 1], "production sheet supplies encrypted set metadata")
        try expect(consumed.count == 1 && consumed[0] == target && sheet.reply?.id == "later", "completion consumes the old selection once and preserves a newer reply")
        await drain(box)
        try expect(model.files.count == 3 && model.sets.isEmpty, "encrypted batches never call plain settlement")
        for (index, call) in model.files.enumerated() {
            try expect(call.file["reply"] as? String == (index == 0 ? target.id : nil) && call.fields["reply"] == nil, "the chosen file.reply is nested and preserved on the bridge")
            if let set = call.file["set"] as? Row {
                try expect(Set(set.keys) == ["id", "size", "index"], "only the strict Together schema crosses the bridge")
            }
        }
        box.close()
    }

    private static func interrupted(_ root: URL) async throws {
        let (box, model) = box(root, "partial")
        let sheet = PhotoBatchSheet(box, files: sources(3))
        sheet.caption = "keep the caption"
        var broken: URL?
        Maker.make = { source, _, _, _, place in
            let destination = place("jpg")!
            try Data([1]).write(to: destination)
            if source.lastPathComponent == "p1.jpg" {
                broken = destination
                try Data([2]).write(to: destination.appendingPathExtension("small"))
                throw Maker.Trouble(words: "Synthetic conversion failure")
            }
            return OutFile(path: destination.path, name: source.lastPathComponent, mime: "image/jpeg")
        }
        sheet.send(); await sheet.sending?.value
        Maker.make = nil
        try expect(box.items.map { $0.file!.name } == ["p0.jpg", "p2.jpg"], "a failed conversion cannot change surviving picked order")
        try expect(box.items.map { $0.file!.batch!.size } == [2, 2] && box.items.map { $0.file!.batch!.index } == [0, 1], "partial preparation creates a complete set of actual survivors")
        try expect(box.items[0].file?.caption == "keep the caption" && Toast.shown.last == "Synthetic conversion failure", "a partial failure keeps caption and reports the failed input")
        try expect(!FileManager.default.fileExists(atPath: broken!.path) && !FileManager.default.fileExists(atPath: broken!.appendingPathExtension("small").path), "failed conversion bytes and thumbnail are cleaned immediately")
        await drain(box)
        try expect(model.files.count == 2, "failed inputs never reach the bridge")
        box.close()

        let (cancelBox, cancelModel) = self.box(root, "selection-cancel")
        let cancelled = PhotoBatchSheet(cancelBox, files: sources(2))
        let gate = Gate()
        var calls = 0, ended = 0
        cancelled.done = { ended += 1 }
        Maker.make = { source, _, _, _, place in
            let destination = place("jpg")!
            try Data([3]).write(to: destination)
            calls += 1
            if calls == 2 { await gate.wait() }
            return OutFile(path: destination.path, name: source.lastPathComponent, mime: "image/jpeg")
        }
        cancelled.send()
        try await until { gate.continuation != nil }
        try expect(cancelBox.items.isEmpty, "a prepared prefix cannot leave before the selection completes")
        let task = cancelled.sending!
        task.cancel(); gate.release(); await task.value
        Maker.make = nil
        await drain(cancelBox)
        try expect(cancelBox.items.isEmpty && cancelModel.files.isEmpty && ended == 0 && !cancelled.busy, "cancellation prevents late enqueue and duplicate completion")
        let contents = try FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent("selection-cancel/outbox").path)
        try expect(contents == ["items.json"], "an interrupted selection leaves no staged files")
        cancelBox.close()
    }

    private static func successful(_ root: URL) async throws {
        let (box, model) = box(root, "success")
        box.sendFiles(items(5, caption: "caption", reply: "target"))
        await drain(box)
        try expect(model.files.count == 3 && box.items.filter { $0.state == .waiting }.count == 2, "at most three batch uploads occupy memory")
        let first = box.items[0].request!, second = box.items[1].request!
        await box.settle([row(first, "held"), row(second, "held")])
        try expect(model.sets.isEmpty && box.items[0].part == 1, "held is upload completion and never message confirmation")
        await drain(box)
        try expect(model.files.count == 5, "held uploads free capacity for later picked members")
        let requests = box.items.compactMap(\.request)
        await box.settle(requests.dropFirst(2).map { row($0, "held") })
        try expect(model.sets.count == 1 && model.sets[0].fields["send"] as? Bool == true, "every held member triggers one successful settlement")
        try expect(model.sets[0].fields["set"] as? String == box.items[0].file?.batch?.id, "settle_set receives the raw ID, without count/index or local flags")
        try expect(box.items.allSatisfy { $0.state == .sending }, "a settlement request does not pretend to confirm delivery")
        await box.settle(requests.map { row($0, "held") })
        try expect(model.sets.count == 1, "repeated status snapshots cannot send the same set twice")
        await box.settle(requests.map { row($0, "confirmed") })
        try expect(box.items.allSatisfy { $0.state == .sent }, "only confirmation finishes the joined message")
        box.forget(box.items[0])
        for _ in 0..<4 { await Task.yield() }
        try expect(box.items.count == 4 && !box.busy && model.sets.count == 1, "removing a terminal member affects only that row and creates no cancellation tombstone")
        box.close()
    }

    private static func failed(_ root: URL) async throws {
        let (box, model) = box(root, "failure")
        let original = items(3, caption: "saved caption", reply: "saved reply")
        box.sendFiles(original); await drain(box)
        let requests = box.items.compactMap(\.request), oldSet = box.items[0].file!.batch!.id
        await box.settle([row(requests[0], "held"), row(requests[2], "failed")])
        try expect(model.sets.isEmpty, "failure waits for the upload still under way")
        await box.settle([row(requests[1], "held")])
        try expect(model.sets.count == 1 && model.sets[0].fields["send"] as? Bool == false, "one failed upload aborts the whole plain set")
        try expect(box.items.allSatisfy { $0.state == .failed }, "held members become retryable after the abort is accepted")
        box.again(box.items[2]); await drain(box)
        try expect(model.files.count == 6 && box.items.map(\.id) == original.map(\.id), "one Retry resends the batch in its original order with stable local row IDs")
        try expect(box.items[0].file!.batch!.id != oldSet && Set(box.items.compactMap { $0.file?.batch?.id }).count == 1, "a retry cannot absorb a late upload from the abandoned attempt")
        try expect(box.items[0].file?.caption == "saved caption" && box.items.allSatisfy { $0.reply == "saved reply" && $0.replyText == "Snapshot quote" }, "batch retry preserves captions and reply snapshots")
        await box.settle(requests.map { row($0, "confirmed") })
        try expect(box.items.allSatisfy { $0.state == .sending }, "late confirmations of the old requests cannot finish a retried batch")
        box.close()
    }

    private static func cancelled(_ root: URL) async throws {
        let (box, model) = box(root, "cancelled")
        box.sendFiles(items(2)); await drain(box)
        let requests = box.items.compactMap(\.request)
        await box.settle([row(requests[0], "held")])
        box.forget(box.items[1])
        for _ in 0..<10 { await Task.yield() }
        try expect(box.items.isEmpty && model.sets.isEmpty, "cancelling a joined message removes its rows but waits for its live upload")
        try expect(model.calls.filter { $0.operation == "cancel_upload" }.count == 1, "only the still-running upload receives cancellation")
        await box.settle([row(requests[1], "cancelled")])
        try expect(model.sets.count == 1 && model.sets[0].fields["send"] as? Bool == false && !box.busy, "late cancellation gives back held bytes and never sends the set")
        box.close()
    }

    private static func handoffCancellation(_ root: URL) async throws {
        let (box, model) = box(root, "handoff-cancel")
        let gate = Gate()
        model.answer = { call in if call.operation == "file" { await gate.wait() }; return nil }
        box.sendFiles(items(2))
        try await until { gate.continuation != nil }
        box.forget(box.items[0])
        try expect(box.items.isEmpty && model.sets.isEmpty, "a handoff in flight holds back cancellation settlement")
        gate.release()
        try await until { model.calls.contains { $0.operation == "cancel_upload" } }
        await box.settle([row(1, "held")])
        try expect(model.files.count == 1 && model.sets.count == 1 && model.sets[0].fields["send"] as? Bool == false, "an acceptance after removal is cancelled and its eventual held upload is abandoned")
        box.close()
    }

    private static func unsubmittedCancellation(_ root: URL) async throws {
        let (box, model) = box(root, "unsubmitted-cancel")
        box.sendFiles(items(4)); await drain(box)
        try expect(box.items[3].state == .waiting, "the fourth selected file is not yet accepted")
        box.forget(box.items[3])
        try expect(box.items.count == 3, "removing an unsubmitted member keeps the rest of the selection")
        await box.settle(box.items.compactMap(\.request).map { row($0, "held") })
        try expect(model.sets.count == 1 && model.sets[0].fields["send"] as? Bool == true, "the surviving held members commit without waiting for a removed file")
        try expect(box.items.map { $0.file?.batch?.index } == [0, 1, 2], "removal keeps the survivors' picked indexes")
        box.close()
    }

    private static func restarted(_ root: URL) async throws {
        let account = root.appendingPathComponent("restart")
        let (old, offline) = box(root, "restart")
        offline.session = nil
        old.sendFiles(items(3, caption: "kept", reply: "kept reply"))
        await drain(old)
        let previous = old.items, context = old.fileContext
        old.close()
        try expect(old.fileContext != context, "closing invalidates suspended selection work")
        let restored = Outbox(), model = Model()
        restored.model = model; restored.open(account)
        try expect(restored.items.count == 3 && restored.items.allSatisfy { $0.state == .failed && $0.request == nil }, "restart restores grouped files without reusing session request numbers")
        try expect(model.calls.isEmpty && restored.items.map { $0.file?.batch } == previous.map { $0.file?.batch }, "opening never silently resends files and preserves batch membership")
        restored.again(restored.items[1]); await drain(restored)
        try expect(model.files.count == 3 && restored.items.allSatisfy { $0.reply == "kept reply" }, "one explicit retry after restart restores the whole file set and quote")
        let requests = restored.items.compactMap(\.request)
        restored.lost(); model.session = 2
        try expect(restored.items.allSatisfy { $0.state == .unsure }, "disconnect makes batch delivery uncertain")
        await restored.settle(requests.map { row($0, "held") })
        try expect(model.sets.isEmpty, "old held statuses cannot settle a new session's set")
        restored.close()

        let (changing, _) = box(root, "changing")
        let sheet = PhotoBatchSheet(changing, files: sources(1)), gate = Gate()
        Maker.make = { source, _, _, _, place in
            let destination = place("jpg")!
            try Data([1]).write(to: destination)
            await gate.wait()
            return OutFile(path: destination.path, name: source.lastPathComponent, mime: "image/jpeg")
        }
        sheet.send(); try await until { gate.continuation != nil }
        let task = sheet.sending!
        changing.close(); changing.open(root.appendingPathComponent("new-account"))
        gate.release(); await task.value; Maker.make = nil
        try expect(changing.items.isEmpty, "preparation finishing after an account change cannot enqueue its files")
        changing.close()
    }

    private static func uncertainHandover(_ root: URL) async throws {
        let (box, model) = box(root, "malformed-answer")
        model.answer = { call in call.operation == "file" ? [:] : nil }
        box.sendFiles(items(2, encrypted: true)); await drain(box)
        try expect(box.items.allSatisfy { $0.state == .unsure && $0.request == nil }, "an unreadable file acknowledgement cannot claim the send definitely failed: \(box.items.map(\.state))")
        await drain(box)
        try expect(model.files.count == 2 && model.sets.isEmpty, "uncertain encrypted acceptances never retry automatically or invoke plain settlement")
        box.close()

        let (interrupted, delayed) = self.box(root, "handoff-restart")
        let gate = Gate()
        delayed.answer = { call in if call.operation == "file" { await gate.wait() }; return nil }
        interrupted.sendFiles(items(3, encrypted: true))
        try await until { gate.continuation != nil }
        try expect(interrupted.items[0].state == .sending && interrupted.items[0].request == nil, "the potentially accepted file is journaled before awaiting the bridge")
        let restored = Outbox()
        restored.open(root.appendingPathComponent("handoff-restart"))
        try expect(restored.items.map(\.state) == [.unsure, .failed, .failed], "restart distinguishes the uncertain handoff from untouched batch members")
        interrupted.close(); gate.release()
        for _ in 0..<6 { await Task.yield() }
        try expect(delayed.files.count == 1, "an old handoff cannot submit the rest after the outbox closes")
        restored.close()
    }

    private static func settleRefusal(_ root: URL) async throws {
        let (box, model) = box(root, "settle-refusal")
        box.sendFiles(items(2)); await drain(box)
        var refuses = true
        model.answer = { call in
            if call.operation == "settle_set" && refuses { throw Engine.Refused(code: "no_session") }
            return nil
        }
        let rows = box.items.compactMap(\.request).map { row($0, "held") }
        await box.settle(rows)
        try expect(box.items.allSatisfy { $0.state == .sending } && model.sets.count == 1, "settlement refusal cannot falsely finish or fail the uploaded set")
        refuses = false
        await box.settle(rows)
        try expect(model.sets.count == 2 && model.sets[1].fields["send"] as? Bool == true, "a later status tick may repeat an unaccepted idempotent settlement")
        box.close()
    }
}
