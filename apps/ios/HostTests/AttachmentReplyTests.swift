#if ATTACHMENT_REPLY_HOST
import Foundation

/// Synthetic inputs exercise the production Draft, attachment actions, and Outbox against a fake bridge.
@main @MainActor enum AttachmentReplyTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () throws -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if try !value() { throw Failed(description: "Line \(line): \(words)") }
    }
    private static func target(_ draft: Draft, id: String = "target", own: Bool = false) -> AttachmentReply {
        draft.reply(to: Message(id: id, thread: "room", own: own))
        return draft.attachmentReply(in: "room")!
    }
    private static func outbox(_ root: URL, _ name: String) -> Outbox {
        let box = Outbox()
        actionRoute(box, .plain)
        box.open(root.appendingPathComponent(name))
        return box
    }
    private static func actionRoute(_ box: Outbox, _ route: PendingAction.Route) {
        box.actionRoute = { _ in .init(route: route, revision: 0) }
        box.checkActionRoute = { _ in route }
        box.actionOnline = { _ in true }
    }
    private static func drain(_ box: Outbox) async {
        await box.pump()
        for _ in 0..<8 { await Task.yield() }
    }
    private static func finish(_ files: AttachmentReplyFiles) async {
        files.send()
        await files.sending?.value
    }
    private static func finish(_ shelf: AttachmentReplyShelf, fails: Bool = false) async {
        await withCheckedContinuation { done in
            if fails { Toast.onSay = { done.resume() } } else { shelf.dismiss = { done.resume() } }
            shelf.send(.init(id: 17))
        }
        shelf.dismiss = {}
        Toast.onSay = nil
    }

    static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent("synthetic")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try drafts()
        try await voiceAndLocation(root)
        try await files(root)
        try await disabledDuringPreparation(root)
        try await stickersAndGIFs(root)
        try await bridgeAndRetry(root)
        try await photoBatchRetry(root)
        try await restarted(root)
        print("Attachment replies: \(checks) offline production regression checks passed")
    }

    private static func drafts() throws {
        let draft = Draft(), keep = Keep()
        let reply = target(draft)
        try expect(reply.id == "target" && reply.name == "Synthetic sender" && reply.text == "Synthetic quote", "snapshot includes the selected quote")
        try expect(draft.attachmentReply(in: "another-room") == nil, "a message cannot become another chat's reply")
        draft.text = "text stays"
        draft.mentions = [.init(person: "generated", at: 0, length: 4)]
        draft.sentAttachment(reply)
        draft.save(keep, "room")
        try expect(draft.replying == nil && draft.text == "text stays" && draft.mentions.count == 1, "consuming an attachment reply preserves text and mentions")
        try expect(keep.draft("room")?.reply == nil, "the consumed reply is removed from the saved draft")
        let own = target(draft, own: true)
        try expect(own.name == "You", "a self reply keeps its display name")
        draft.stopReplying()
        let same = target(draft, own: true)
        draft.sentAttachment(own)
        try expect(draft.attachmentReply(in: "room") == same, "an older task cannot consume a newly selected use of the same target")
        let later = target(draft, id: "later")
        draft.sentAttachment(same)
        try expect(draft.attachmentReply(in: "room") == later, "an older task cannot consume another target")
        draft.edit(Message(id: "edit", thread: "room"))
        try expect(draft.attachmentReply(in: "room") == nil, "editing does not produce an attachment reply")
        draft.stopEditing()
        draft.sentAttachment(later)
        try expect(draft.replying?.id == "later", "editing invalidates an in-flight selection without losing the original draft")

        let saved = Keep(), restored = Draft()
        saved.setDraft(.init(reply: "not-yet-loaded"), "room")
        restored.load(saved, "room")
        let pending = restored.attachmentReply(in: "room")!
        try expect(pending.id == "not-yet-loaded" && pending.name == nil && pending.text == nil, "a restored reply does not wait for its row to load")
        restored.sentAttachment(pending)
        restored.found([Message(id: pending.id, thread: "room")])
        try expect(restored.attachmentReply(in: "room") == nil, "a consumed restored reply cannot come back when history loads")
        restored.load(saved, "room")
        restored.stopReplying()
        restored.found([Message(id: pending.id, thread: "room")])
        try expect(restored.attachmentReply(in: "room") == nil, "cancel also clears an unresolved saved reply")
        restored.load(saved, "room")
        _ = target(restored, id: "new-choice")
        restored.sentAttachment(restored.attachmentReply(in: "room"))
        restored.found([Message(id: pending.id, thread: "room")])
        try expect(restored.attachmentReply(in: "room") == nil, "choosing a new target discards the old unresolved ID")
        let wrong = Outbox.Item(thread: "elsewhere", sticker: 17).answering(reply)
        try expect(wrong.reply == nil, "an attachment snapshot cannot cross threads")
    }

    private static func voiceAndLocation(_ root: URL) async throws {
        let box = outbox(root, "composer"), model = Model(), draft = Draft(), keep = Keep()
        model.session = nil
        box.model = model
        actionRoute(box, .encrypted)
        let composer = AttachmentReplyComposer(box, draft, keep, thread: "room")
        var sent = 0
        composer.sent = { sent += 1 }
        let voice = OutFile(path: root.appendingPathComponent("voice.m4a").path, name: "Voice.m4a", mime: "audio/mp4", shape: [2, 30, 80], voice: true)
        _ = target(draft)
        draft.text = "unsent words"
        composer.postAttachment(voice)
        try expect(box.items.count == 1 && box.items[0].reply == "target" && box.items[0].file == voice, "the production voice path queues the file with its reply and waveform")
        try expect(draft.replying == nil && keep.draft("room")?.reply == nil && draft.text == "unsent words", "voice consumption persists without emptying typed words")
        composer.postAttachment(voice)
        try expect(box.items[1].reply == nil && sent == 2, "a second voice send does not reuse the first reply")

        _ = target(draft, id: "location")
        composer.place()
        try expect(box.items.count == 2 && draft.replying?.id == "location", "opening the location consent queues nothing and preserves the target")
        composer.finder.answer = { nil }
        await composer.asked!.yes()
        try expect(box.items.count == 2 && draft.replying?.id == "location", "a failed location lookup retains its reply")
        composer.finder.answer = {
            await Task.yield()
            _ = target(draft, id: "later-location")
            return .init(latitude: 1.25, longitude: 2.5)
        }
        await composer.asked!.yes()
        try expect(box.items.last?.place == [1.25, 2.5] && box.items.last?.reply == "location", "location captures the accepted reply before async lookup")
        try expect(draft.replying?.id == "later-location", "a delayed location does not consume a newer reply")
        box.close()
    }

    private static func disabledDuringPreparation(_ root: URL) async throws {
        let box = outbox(root, "permission"), model = Model(), draft = Draft()
        box.model = model
        let original = target(draft), staged = root.appendingPathComponent("temporary.jpg")
        draft.text = "Keep this draft"
        let selection = AttachmentReplyFiles(box, files: [root.appendingPathComponent("source.jpg")], thread: "room", encrypted: false, reply: original)
        selection.initialCaption = draft.text
        selection.caption = draft.text
        selection.consumed = draft.sentCaption
        selection.sent = draft.sentAttachment
        var dismissed = false
        selection.dismiss = { dismissed = true }
        Maker.prepare = { _ in
            try Data([1]).write(to: staged)
            model.sendingAllowed = false
            return OutFile(path: staged.path, name: "photo.jpg", mime: "image/jpeg")
        }
        await finish(selection)
        Maker.prepare = nil
        try expect(!dismissed && box.items.isEmpty && model.sends.isEmpty, "late send disable leaves attachment review open and queues nothing")
        try expect(draft.text == "Keep this draft" && draft.attachmentReply(in: "room") == original, "the caption and reply survive")
        try expect(!FileManager.default.fileExists(atPath: staged.path), "rejected prepared copies are discarded")
    }

    private static func files(_ root: URL) async throws {
        let box = outbox(root, "files"), draft = Draft(), keep = Keep()
        let sheets = AttachmentReplySheets(draft, keep, thread: "room")
        let original = target(draft)
        let inputs = ["one.jpg", "two.pdf", "three.jpg"].map { root.appendingPathComponent($0) }
        let send = AttachmentReplyFiles(box, files: inputs, thread: "room", encrypted: true, reply: original)
        draft.text = "  picture caption  "
        send.initialCaption = draft.attachmentCaption
        send.caption = send.initialCaption
        send.consumed = draft.sentCaption
        send.sent = sheets.sentAttachment
        Maker.prepare = { url in
            await Task.yield()
            _ = target(draft, id: "later-file")
            // Mimic a SwiftUI refresh while a file is being prepared.
            send.reply = draft.attachmentReply(in: "room")
            return OutFile(path: url.path, name: url.lastPathComponent, mime: url.pathExtension == "jpg" ? "image/jpeg" : "application/pdf")
        }
        await finish(send)
        Maker.prepare = nil
        try expect(draft.text.isEmpty, "the accepted caption is removed from the composer")
        draft.text = "New draft"
        draft.sentCaption("Old draft")
        try expect(draft.text == "New draft", "a late completion preserves new text")
        draft.mentions = [.init(person: "person", at: 0, length: 3)]
        try expect(draft.attachmentCaption.isEmpty, "mention ranges stay in the composer")
        draft.mentions = []
        draft.text = ""
        try expect(box.items.count == 3 && box.items[0].reply == original.id && box.items[0].replyName == original.name && box.items[0].replyText == original.text, "the first prepared file keeps the send-time target while preparation suspends")
        try expect(box.items.dropFirst().allSatisfy { $0.reply == nil }, "the rest of the selection observes the consumed reply, as on Android")
        try expect(box.items.map { $0.file?.caption } == ["picture caption", "", ""], "the existing first-picture caption behavior is preserved")
        try expect(draft.replying?.id == "later-file" && keep.draft("room")?.reply == "later-file", "a batch's completion saves the newer draft reply")

        let partial = AttachmentReplyFiles(box, files: inputs, thread: "room", encrypted: false, reply: draft.attachmentReply(in: "room"))
        partial.sent = sheets.sentAttachment
        Maker.prepare = { url in
            if url == inputs[0] { throw Maker.Trouble(words: "Synthetic preparation failure") }
            return OutFile(path: url.path, name: url.lastPathComponent, mime: "application/pdf")
        }
        await finish(partial)
        try expect(box.items.count == 5 && box.items[3].reply == "later-file" && box.items[4].reply == nil, "the first surviving file in a partial failure takes the reply")
        try expect(draft.replying == nil, "a partial batch consumes the reply once items are queued")
        let failed = target(draft, id: "failed-files")
        let none = AttachmentReplyFiles(box, files: inputs, thread: "room", encrypted: true, reply: failed)
        none.sent = sheets.sentAttachment
        Maker.prepare = { _ in throw Maker.Trouble(words: "Synthetic preparation failure") }
        await finish(none)
        Maker.prepare = nil
        try expect(box.items.count == 5 && draft.attachmentReply(in: "room") == failed, "total preparation failure queues nothing and retains the target")

        let document = AttachmentReplyFiles(box, files: [inputs[1]], thread: "room", encrypted: true, reply: failed)
        document.sent = sheets.sentAttachment
        document.caption = "separate caption"
        await finish(document)
        try expect(box.items[box.items.count - 2].reply == failed.id && box.items.last?.reply == nil && box.items.last?.text == "separate caption", "a separate caption does not reuse the reply already taken by its document")
        let once = AttachmentReplyFiles(box, files: [inputs[0]], thread: "room", encrypted: true, reply: target(draft, id: "once"))
        once.once = true
        once.sent = sheets.sentAttachment
        await finish(once)
        try expect(box.items.last?.file?.once == true && box.items.last?.reply == "once", "a supported view-once photo keeps the selected reply")
        let cancelledReply = target(draft, id: "cancelled-files")
        let cancelled = AttachmentReplyFiles(box, files: inputs, thread: "room", encrypted: true, reply: cancelledReply)
        cancelled.sent = sheets.sentAttachment
        let beforeCancel = box.items.count
        Maker.prepare = { _ in throw CancellationError() }
        await finish(cancelled)
        Maker.prepare = nil
        try expect(box.items.count == beforeCancel && draft.attachmentReply(in: "room") == cancelledReply && !cancelled.busy, "cancelling preparation preserves the reply and queues no prefix")
        box.close()
    }

    private static func stickersAndGIFs(_ root: URL) async throws {
        let box = outbox(root, "shelf"), model = Model(), draft = Draft(), keep = Keep()
        model.session = nil
        box.model = model
        let sheets = AttachmentReplySheets(draft, keep, thread: "room")
        let listed = AttachmentReplyShelf(box, model, thread: "room", encrypted: false, reply: target(draft, id: "listed"))
        listed.sent = sheets.sentAttachment
        await finish(listed)
        try expect(box.items.last?.sticker == 17 && box.items.last?.reply == "listed" && draft.replying == nil, "the production catalog sticker path queues and consumes its quote")
        let copied = target(draft, id: "copied")
        listed.reply = copied
        listed.sendRecent(thread: "source", message: "sticker-message")
        try expect(box.items.last?.copied == ["source", "sticker-message"] && box.items.last?.reply == "copied", "the recent-sticker path carries its reply separately from its source message")

        for (encrypted, ending) in [(false, "gif"), (false, "webp"), (true, "mp4"), (true, "gif")] {
            let id = "gif-\(encrypted)-\(ending)"
            let reply = target(draft, id: id)
            let shelf = AttachmentReplyShelf(box, model, thread: "room", encrypted: encrypted, reply: reply)
            shelf.gifs = true
            shelf.sent = sheets.sentAttachment
            FileType.forcedEnding = ending
            model.answer = { call in
                if call.operation == "gif_file" {
                    await Task.yield()
                    _ = target(draft, id: "after-" + id)
                    shelf.reply = draft.attachmentReply(in: "room")
                }
                return ["request": 900]
            }
            await finish(shelf)
            try expect(box.items.last?.reply == id && box.items.last?.file != nil, "GIF download/conversion keeps its send-time reply: \(id)")
            try expect(draft.replying?.id == "after-" + id && !shelf.busy, "GIF completion leaves a newer selection alone: \(id)")
            try expect(box.items.last?.file?.gif == encrypted, "the existing plain/encrypted GIF flag is preserved")
        }
        let failed = target(draft, id: "failed-gif")
        let shelf = AttachmentReplyShelf(box, model, thread: "room", encrypted: true, reply: failed)
        shelf.gifs = true
        shelf.sent = sheets.sentAttachment
        let before = box.items.count
        model.answer = { _ in throw Maker.Trouble(words: "Synthetic download failure") }
        await finish(shelf, fails: true)
        try expect(box.items.count == before && draft.attachmentReply(in: "room") == failed && !shelf.busy, "download failure retains the reply for another GIF attempt")
        model.answer = nil
        FileType.forcedEnding = "gif"
        Maker.failGIF = true
        await finish(shelf, fails: true)
        Maker.failGIF = false
        FileType.forcedEnding = nil
        try expect(box.items.count == before && draft.attachmentReply(in: "room") == failed && !shelf.busy, "conversion failure retains the reply")
        box.close()
    }

    private static func bridgeAndRetry(_ root: URL) async throws {
        let box = outbox(root, "bridge"), model = Model(), draft = Draft()
        box.model = model
        let reply = target(draft)
        let parts = [
            OutFile(path: "/synthetic/doc", name: "Doc.pdf", mime: "application/pdf"),
            OutFile(path: "/synthetic/voice", name: "Voice.m4a", mime: "audio/mp4", shape: [2, 25, 75], voice: true),
            OutFile(path: "/synthetic/photo", name: "Photo.jpg", mime: "image/jpeg", caption: "caption", width: 32, height: 24, once: true),
            OutFile(path: "/synthetic/gif", name: "Animation.gif", mime: "image/gif"),
            OutFile(path: "/synthetic/video", name: "Animation.mp4", mime: "video/mp4", gif: true),
            OutFile(path: "/synthetic/sticker", name: "Sticker.webp", mime: "image/webp", sticker: true),
        ]
        let items = parts.map { Outbox.Item(thread: "room", file: $0).answering(reply) } + [
            Outbox.Item(thread: "room", sticker: 17).answering(reply),
            Outbox.Item(thread: "room", copied: ["source", "original-sticker"]).answering(reply),
            Outbox.Item(thread: "room", place: [1.25, 2.5]).answering(reply),
        ]
        var firstCalls: [Model.Call] = []
        // Finish each upload before the next, respecting the shared outbox's upload concurrency limit.
        for item in items {
            actionRoute(box, item.place == nil ? .plain : .encrypted)
            box.send(item)
            await drain(box)
            let waiting = box.items.first { $0.id == item.id }!
            try expect(waiting.state == .sending, "the attachment reaches bridge handover")
            let call = model.sends.last!
            firstCalls.append(call)
            try expect(call.reply == reply.id && call.thread == "room", "the JSON bridge gets the saved attachment target")
            try expect(JSONSerialization.isValidJSONObject(call.fields), "attachment bridge fields serialize as JSON")
            try expect(call.fields["replyName"] == nil && call.fields["replyText"] == nil, "only the ID crosses the bridge")
            if let file = item.file {
                let fields = call.fields["file"] as! Row
                try expect(call.fields["reply"] == nil && fields["reply"] as? String == reply.id, "file.reply is nested inside the strict Outgoing payload")
                try expect(fields["caption"] as? String == file.caption && fields["shape"] as? [Int] == file.shape && fields["voice"] as? Bool == file.voice && fields["gif"] as? Bool == file.gif && fields["once"] as? Bool == file.once, "reply wiring preserves attachment metadata")
            }
            await box.settle([["request": waiting.request!, "state": "failed", "reason": "never_left"]])
            let failed = box.items.first { $0.id == item.id }!
            try expect(failed.state == .failed && failed.reply == reply.id && failed.replyText == reply.text, "a failed attachment retains its quote")
            _ = target(draft, id: "unrelated-new-draft")
            box.again(failed)
            await drain(box)
            let retry = box.items.first { $0.id == item.id }!
            try expect(model.sends.last?.reply == reply.id && retry.id == item.id && retry.request != waiting.request, "explicit retry uses the item's old reply and a fresh request")
            await box.settle([["request": retry.request!, "state": "confirmed"]])
        }
        try expect(firstCalls.count == items.count, "all supported attachment routes reach the production outbox")
        try expect(firstCalls[parts.count + 1].fields["message"] as? String == "original-sticker", "the source sticker ID is not replaced by the reply ID")
        try expect(firstCalls.last?.fields["latitude"] as? Double == 1.25 && firstCalls.last?.fields["longitude"] as? Double == 2.5, "location coordinates accompany the top-level reply")
        let uncertain = Outbox.Item(thread: "room", file: parts[0]).answering(reply)
        box.send(uncertain)
        await drain(box)
        box.lost()
        let unsure = box.items.first { $0.id == uncertain.id }!
        try expect(unsure.state == .unsure, "a lost session leaves the existing uncertain-send behavior")
        box.again(unsure)
        await drain(box)
        try expect(model.sends.last?.reply == reply.id, "retrying an uncertain attachment retains its reply")
        await box.settle([["request": box.items.first { $0.id == uncertain.id }!.request!, "state": "confirmed"]])
        for item in [Outbox.Item(thread: "room", file: parts[0]), .init(thread: "room", sticker: 17),
                     .init(thread: "room", copied: ["source", "other-sticker"]), .init(thread: "room", place: [3, 4])] {
            actionRoute(box, item.place == nil ? .plain : .encrypted)
            box.send(item)
            await drain(box)
            await box.settle([["request": box.items.first { $0.id == item.id }!.request!, "state": "confirmed"]])
        }
        try expect(model.sends.suffix(4).allSatisfy { $0.reply == nil }, "ordinary attachments omit the field instead of inheriting an earlier reply")
        box.close()
    }

    private static func photoBatchRetry(_ root: URL) async throws {
        let box = outbox(root, "batch-retry"), model = Model(), draft = Draft()
        box.model = model
        let reply = target(draft, id: "batch-reply")
        let selection = PhotoBatch.plan([
            OutFile(path: "/synthetic/first.jpg", name: "First.jpg", mime: "image/jpeg"),
            OutFile(path: "/synthetic/second.jpg", name: "Second.jpg", mime: "image/jpeg"),
        ], caption: "batch caption", encrypted: false, replying: true)
        box.sendFiles(selection.files.enumerated().map { index, file in
            Outbox.Item(thread: "room", file: file).answering(index == 0 ? reply : nil)
        })
        await drain(box)
        let originals = box.items
        try expect(originals.count == 2 && originals[0].reply == reply.id && originals[1].reply == nil, "a plain joined photo set carries one reply on its first member")
        await box.settle([["request": originals[0].request!, "state": "failed"], ["request": originals[1].request!, "state": "held"]])
        try expect(box.items.allSatisfy { $0.state == .failed }, "a failed joined set can be retried together")
        box.again(box.items[0])
        await drain(box)
        try expect(box.items[0].reply == reply.id && box.items[1].reply == nil && box.items[0].file?.caption == "batch caption", "batch retry preserves first-member reply and caption semantics")
        try expect(model.sends.suffix(2).first?.reply == reply.id && model.sends.last?.reply == nil, "batch retry emits the same quote only once")
        try expect(box.items[0].file?.batch?.id != originals[0].file?.batch?.id, "batch retry can renew the set identity without changing the reply")
        box.close()
    }

    private static func restarted(_ root: URL) async throws {
        let folder = root.appendingPathComponent("restart")
        let old = Outbox(), draft = Draft()
        old.open(folder)
        let reply = target(draft, id: "before-restart")
        let file = old.place("pdf")!
        try Data([1, 2, 3]).write(to: file)
        let item = Outbox.Item(thread: "room", file: OutFile(path: file.path, name: "Saved.pdf", mime: "application/pdf")).answering(reply)
        old.send(item)
        await drain(old)
        old.close()
        // A legacy journal may contain these rows. New first-dispatch actions are memory-only.
        let legacy = [item, Outbox.Item(thread: "room", sticker: 17).answering(reply),
                      Outbox.Item(thread: "room", copied: ["source", "sticker"]).answering(reply),
                      Outbox.Item(thread: "room", place: [1, 2]).answering(reply)]
        try JSONEncoder().encode(legacy).write(to: folder.appendingPathComponent("outbox/items.json"))
        let restored = Outbox(), model = Model()
        restored.model = model
        restored.open(folder)
        try expect(restored.items.count == 4 && restored.items.allSatisfy { $0.state == .failed && $0.reply == reply.id && $0.replyName == reply.name && $0.replyText == reply.text }, "restart restores all attachment quote metadata with explicit retry required")
        try expect(model.calls.isEmpty, "opening the queue performs no sends")
        for saved in restored.items {
            actionRoute(restored, saved.place == nil ? .plain : .encrypted)
            restored.again(saved)
            await drain(restored)
            await restored.settle([["request": restored.items.first { $0.id == saved.id }!.request!, "state": "confirmed"]])
        }
        try expect(model.sends.count == 4 && model.sends.allSatisfy { $0.reply == reply.id }, "restart retry uses each saved reply without a composer")
        try expect(restored.items.first { $0.file != nil }?.file?.path == file.path, "file restoration keeps the prepared content")
        let plain = Outbox.Item(thread: "room", sticker: 17)
        var fields = try JSONSerialization.jsonObject(with: JSONEncoder().encode(plain)) as! Row
        for key in ["reply", "replyName", "replyText", "link"] { fields.removeValue(forKey: key) }
        let decoded = try JSONDecoder().decode(Outbox.Item.self, from: JSONSerialization.data(withJSONObject: fields))
        try expect(decoded.reply == nil && decoded.sticker == 17, "older queue entries remain readable without reply fields")
        restored.close()
    }
}
#endif
