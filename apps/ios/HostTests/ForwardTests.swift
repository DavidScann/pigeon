import Foundation

@main @MainActor enum ForwardTests {
    static var checks = 0
    struct Failure: Error { let line: Int; let words: String }
    static func expect(_ value: @autoclosure () -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failure(line: line, words: words) }
    }
    static func until(_ condition: () -> Bool) async throws {
        for _ in 0..<1_000 { if condition() { return }; try await Task.sleep(nanoseconds: 1_000_000) }
        throw Failure(line: #line, words: "Timed out waiting for synthetic work")
    }
    static func main() async throws {
        try voice()
        try attribution()
        try await delivery()
        try await batches()
        try await adapter()
        try await incoming()
        print("Forwarding: \(checks) offline regression checks passed")
    }
    static func temporary() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("forward-tests-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }
    static func ogg() -> Data {
        var bytes = Array("OggS".utf8) + Array(repeating: UInt8(0), count: 23)
        bytes[26] = 1
        bytes += [19] + Array("OpusHead".utf8) + [1, 1, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 0]
        return Data(bytes)
    }
    static func voice() throws {
        try expect(ForwardVoice.format(ogg())?.mime == "audio/ogg; codecs=opus", "Android Opus keeps its supported voice MIME")
        for bytes in [Data(), Data("OggS".utf8), Data("caff-opus-playback".utf8), Data("ID3-mp3".utf8)] {
            try expect(ForwardVoice.format(bytes) == nil, "unsupported/truncated voice is a useful ordinary file")
        }
        try expect(ForwardVoice.format(Data([0, 0, 0, 24] + Array("ftypM4A ".utf8)))?.mime == "audio/mp4", "MP4 voice remains voice")
        try expect(ForwardVoice.shape(seconds: .nan, bars: [-1, 50, 200]) == [0, 0, 50, 100], "waveforms are bounded and unknown duration is safe")
        try expect(ForwardVoice.shape(seconds: 5.9, bars: Array(repeating: 2, count: 300)).count == 257, "waveform matches the existing bridge cap")
    }
    static func attribution() throws {
        let row: Row = ["id": "m", "thread": "t", "sender": "200", "body": "Generated", "forwarded": true]
        let message = Message(row, me: "100")
        try expect(message.forwarded && message.spoken.hasPrefix("Forwarded, "), "attribution is visible to accessibility")
        try expect(!Message([:], me: "100").forwarded, "old unmarked rows stay unmarked")
        var removed = row; removed["unsent"] = true
        try expect(!Message(removed, me: "100").spoken.hasPrefix("Forwarded"), "unsent content has no forwarded heading")
    }
    static func delivery() async throws {
        let directory = try temporary()
        defer { try? FileManager.default.removeItem(at: directory) }
        let delivery = ForwardDelivery()
        delivery.open(directory)
        var accepted = false
        let task = Task { await delivery.send(in: "t", current: { true }) { accepted = true; return ["request": 7] } }
        try await until { accepted }
        try expect(delivery.busy, "acceptance waits for a receipt")
        delivery.settle([["request": 7, "state": "sent"]])
        try expect(delivery.busy, "plain sent is not confirmation")
        delivery.settle([["request": 7, "state": "failed", "reason": "unconfirmed"]])
        let unknown = await task.value
        try expect(unknown == .unknown && !delivery.busy, "plain unconfirmed failure cannot become retryable")
        try expect(ForwardDelivery.State.outcome(["state": "not_sent"]) == .failed, "a definite miss can retry")
        try expect(ForwardDelivery.State.outcome(["state": "failed", "reason": "rejected"]) == .refused, "plain rejection is a refusal")
        try expect(ForwardDelivery.State.outcome(["state": "unconfirmed"]) == .unknown, "encrypted uncertainty is terminal")
        for reason in ["not_sent", "session_ended", "unconfirmed", "future_unknown_error", ""] {
            try expect(ForwardDelivery.State.outcome(["state": "failed", "reason": reason]) == .unknown, "plain socket/unknown failures cannot prove a miss")
        }
        for reason in ["never_left", "unknown_message", "thread_changed", "upload_failed", "cancelled"] {
            try expect(ForwardDelivery.State.outcome(["state": "failed", "reason": reason]) == .failed, "only Android's proven plain misses permit fallback")
        }
        // Confirmation may race the bridge's return of its request ID.
        let confirmed = await delivery.send(in: "t", current: { true }) { delivery.settle([["request": 8, "state": "confirmed"]]); return ["request": 8] }
        try expect(confirmed == .confirmed, "early receipts are not lost")
        accepted = false
        let pending = Task { await delivery.send(in: "t", current: { true }) { accepted = true; return ["request": 9] } }
        try await until { accepted }
        delivery.lost()
        let lost = await pending.value
        try expect(lost == .unknown, "disconnect never resubmits a handed-over request")
        delivery.open(directory)
        try expect(!delivery.busy, "restart restores no automatic sends")
        let journal = try String(contentsOf: directory.appendingPathComponent("forwarding/receipts.json"), encoding: .utf8)
        try expect(journal.contains("unknown") && !journal.contains("sending") && !journal.contains("Generated"), "durable receipts contain state without message content")
        var current = true
        let disabled = await delivery.send(in: "t", current: { current }) {
            current = false
            throw Engine.Refused(code: "sending_off")
        }
        try expect(disabled == .refused && !delivery.busy, "a pre-handover refusal is definite even after the switch changes")
        current = true
        let stale = await delivery.send(in: "t", current: { current }) { current = false; return ["request": 10] }
        try expect(stale == .unknown && !delivery.busy, "account or privacy change during handover is uncertain")
    }
    static func batches() async throws {
        var sends: [String] = [], ready = true, kind = 2, prepared: [Int] = [], fail = true
        let flow = ForwardFlow()
        flow.driver = .init(original: true, text: nil, current: { ready }, route: { _ in kind }, count: { 3 }, prepare: { index, _ in
            prepared.append(index)
            return .init(file: OutFile(path: "generated", name: "\(index)", mime: "application/octet-stream"))
        }, send: { thread, payload in
            guard case .file(let file, let forwarded, _) = payload else { throwaway(); return .refused }
            sends.append(thread + file.name + (forwarded ? "+" : "-"))
            if file.name == "1" && fail { fail = false; return .failed }
            return .confirmed
        })
        flow.press("a", encrypted: true); flow.press("a", encrypted: true)
        try await until { flow.state("a") == .failed }
        try expect(sends == ["a0+", "a1+"], "duplicate taps cannot duplicate the queued batch")
        flow.press("a", encrypted: true)
        try await until { flow.state("a") == .sent }
        try expect(sends == ["a0+", "a1+", "a1+", "a2+"] && prepared == [0, 1, 1, 2], "retry resumes at the proven miss")
        flow.press("a", encrypted: true)
        try expect(!flow.canSend("a"), "confirmed destination is never pressed again")
        kind = 1
        flow.press("changed", encrypted: true)
        try await until { flow.state("changed") == .refused }
        try expect(sends.count == 4, "an encrypted destination can never silently downgrade")
        ready = false
        flow.press("new-account", encrypted: true)
        try await until { flow.state("new-account") == .refused }
        try expect(sends.count == 4, "account changes cannot send prepared data")
        // Ordinary originals are forwarded by ID; a definite failure alone enables a marked copy.
        var named = 0, copied = 0
        let server = ForwardFlow()
        server.driver = .init(original: true, text: "Generated", current: { true }, route: { _ in 1 }, count: { 1 }, prepare: { _, _ in fatalError() }, send: { _, payload in
            if case .named = payload { named += 1; return named == 1 ? .unknown : .failed }
            if case .text(_, let marked, _) = payload { copied += marked ? 1 : 0 }
            return .confirmed
        })
        server.press("uncertain", encrypted: false)
        try await until { server.state("uncertain") == .unknown }
        try expect(copied == 0 && !server.canSend("uncertain"), "uncertain server forward has no copy and no Retry")
        server.press("definite", encrypted: false)
        try await until { server.state("definite") == .sent }
        try expect(named == 2 && copied == 1, "definite server failure permits exactly one fallback copy")
        server.close(); server.press("closed", encrypted: false)
        try expect(server.state("closed") == .ready, "closing the sheet prevents future batches")
        var kept: [Int] = []
        let skipping = ForwardFlow()
        skipping.driver = .init(original: false, text: nil, current: { true }, route: { _ in 2 }, count: { 3 }, prepare: { index, _ in
            if index == 1 { throw ForwardFlow.Trouble(words: "Too large here", skip: true) }
            return .init(file: OutFile(path: "generated", name: "\(index)", mime: "application/octet-stream"))
        }, send: { _, payload in if case .file(let file, _, _) = payload { kept.append(Int(file.name)!) }; return .confirmed })
        skipping.press("skip", encrypted: true)
        try await until { skipping.state("skip") == .refused }
        try expect(kept == [0, 2] && !skipping.canSend("skip"), "one unsupported file does not lose the rest or offer a duplicate batch")
        // Several destinations can be pressed, but only one request leaves at a time.
        var order: [String] = [], resume: CheckedContinuation<ForwardDelivery.State, Never>?
        let serial = ForwardFlow()
        serial.driver = .init(original: false, text: "Generated", current: { true }, route: { _ in 1 }, count: { 1 }, prepare: { _, _ in fatalError() }, send: { thread, _ in
            order.append(thread)
            return await withCheckedContinuation { resume = $0 }
        })
        serial.press("first", encrypted: false); serial.press("second", encrypted: false)
        try await until { resume != nil }
        try expect(order == ["first"] && serial.state("second") == .waiting, "destinations are queued in press order")
        let first = resume; resume = nil; first?.resume(returning: .confirmed)
        try await until { order.count == 2 && resume != nil }
        try expect(serial.state("first") == .sent, "the next destination starts only after confirmation")
        resume?.resume(returning: .unknown); resume = nil
        try await until { serial.state("second") == .unknown }
        // Destination encryption changing while preparation suspends must still be caught.
        let directory = try temporary()
        defer { try? FileManager.default.removeItem(at: directory) }
        let staged = directory.appendingPathComponent("private.bin")
        var encryptedKind = 2, leaked = false
        let changed = ForwardFlow()
        changed.driver = .init(original: false, text: nil, current: { true }, route: { _ in encryptedKind }, count: { 1 }, prepare: { _, _ in
            try Data([1]).write(to: staged); encryptedKind = 1
            return .init(file: OutFile(path: staged.path, name: "file", mime: "application/octet-stream"), paths: [staged])
        }, send: { _, _ in leaked = true; return .confirmed })
        changed.press("changed", encrypted: true)
        try await until { changed.state("changed") == .refused }
        try expect(!leaked && !FileManager.default.fileExists(atPath: staged.path), "late route changes clean prepared bytes without a send")
        let invalid = ForwardFlow()
        invalid.driver = .init(original: true, text: nil, current: { true }, route: { _ in 2 }, count: { 1 },
            prepare: { _, _ in throw Engine.Refused(code: "forward") }, send: { _, _ in fatalError("A removed source must not send") })
        invalid.press("removed", encrypted: true)
        try await until { invalid.state("removed") == .refused }
        try expect(!invalid.canSend("removed"), "a privacy refusal during preparation is terminal")
        let retryRoute = ForwardFlow()
        var retryKind = 2, tried = 0
        retryRoute.driver = .init(original: true, text: "Generated", current: { true }, route: { _ in retryKind }, count: { 1 },
            prepare: { _, _ in fatalError() }, send: { _, _ in tried += 1; return .failed })
        retryRoute.press("changed-after-failure", encrypted: true)
        try await until { retryRoute.state("changed-after-failure") == .failed }
        retryKind = 1
        retryRoute.press("changed-after-failure", encrypted: false)
        try expect(retryRoute.state("changed-after-failure") == .refused && tried == 1, "retry cannot change a batch to a new encryption route or replay its confirmed files")
    }
    static func throwaway() {}
    static func incoming() async throws {
        let directory = try temporary()
        defer { try? FileManager.default.removeItem(at: directory) }
        let model = Model(), box = Outbox(directory)
        let photo = directory.appendingPathComponent("photo.jpg"), document = directory.appendingPathComponent("document.txt")
        for file in [photo, document] { try Data([1, 2, 3]).write(to: file) }
        for (files, asFiles, text, caption) in [
            ([photo], false, Optional("Don’t drop the file"), ""),
            ([photo, photo], false, nil, "Ambiguous"),
            ([photo], true, nil, "File mode"),
            ([photo], false, nil, String(repeating: "🌍", count: 5001))
        ] {
            let flow = ForwardFlow()
            flow.configure(model: model, outbox: box, message: nil, files: files, text: text, asFiles: asFiles, caption: caption)
            try expect(!flow.canSend("plain"), "a mixed or malformed share must never send just the text or a subset of files")
        }
        var request = 1000
        model.answer = { call in
            guard call.op == "forward_file" else { throw Engine.Refused(code: "unexpected") }
            request += 1
            box.forwarding.settle([["request": request, "state": "confirmed"]])
            return ["request": request]
        }
        let unsupported = ForwardFlow()
        unsupported.configure(model: model, outbox: box, message: nil, files: [document], text: nil, caption: "Caption")
        unsupported.press("plain", encrypted: false)
        try await until { unsupported.state("plain") == .failed }
        try expect(model.calls.isEmpty, "an unsupported caption cannot send a silent uncaptioned file")
        for destination in ["plain", "sealed"] {
            for asFiles in [true, false] {
                let caption = asFiles ? "" : "Coffee ☕️", flow = ForwardFlow()
                let before = model.calls.count
                flow.configure(model: model, outbox: box, message: nil, files: [photo], text: nil, asFiles: asFiles, caption: caption)
                try expect(model.calls.count == before, "review alone never sends")
                flow.press(destination, encrypted: destination == "sealed")
                try await until { flow.state(destination) == .sent }
                let call = model.calls.last!, file = call.fields.row("file")!
                try expect(model.calls.count == before + 1 && call.fields["source"] == nil && call.fields["message"] == nil, "each recipient receives one new attachment")
                try expect(file.text("caption") == caption && file.text("mime") == (asFiles ? "application/octet-stream" : "image/jpeg"), "the chosen caption and mode reach the uploader")
            }
        }
        let remaining = try FileManager.default.contentsOfDirectory(atPath: directory.path)
        try expect(Set(remaining) == ["photo.jpg", "document.txt", "forwarding"], "temporary copies, including a refused caption, are removed")
    }
    static func adapter() async throws {
        let directory = try temporary()
        defer { try? FileManager.default.removeItem(at: directory) }
        let model = Model(), outbox = Outbox(directory), flow = ForwardFlow()
        let message = Message(["id": "android-voice", "thread": "source", "sender": "200", "kind": "Voice"], me: "100")
        var uploaded: Data?, attachment: Row = [:]
        model.answer = { call in
            switch call.op {
            case "parts": return ["encrypted": true, "seconds": 4.0, "bars": [20, 60], "parts": []]
            case "begin_transfer": return ["transfer": 3]
            case "end_transfer": return [:]
            case "forward_fetch":
                try ogg().write(to: URL(fileURLWithPath: call.fields.text("to")))
                return [:]
            case "forward_file":
                attachment = call.fields.row("file")!
                uploaded = try Data(contentsOf: URL(fileURLWithPath: attachment.text("path")))
                outbox.forwarding.settle([["request": 20, "state": "confirmed"]])
                return ["request": 20]
            default: throw Engine.Refused(code: "question")
            }
        }
        flow.configure(model: model, outbox: outbox, message: message, files: [], text: nil)
        model.sendingAllowed = false
        try expect(flow.driver?.current() == false, "disabling sending invalidates a previously configured forward")
        model.sendingAllowed = true
        flow.press("sealed", encrypted: true)
        try await until { flow.state("sealed") == .sent }
        try expect(uploaded == ogg() && attachment.flag("voice"), "Android voice is forwarded as voice using the original Opus bytes")
        try expect(attachment.text("mime") == "audio/ogg; codecs=opus" && attachment["shape"] as? [Int] == [4, 20, 60], "voice metadata reaches the existing uploader")
        try expect(!model.calls.contains { $0.op == "fetch" || $0.op == "text" || $0.op == "copy_sticker" }, "forward copy uses the marked route and bypasses CAF playback")
        let call = model.calls.first { $0.op == "forward_file" }!
        try expect(call.fields.text("source") == "source" && call.fields.text("message") == message.id, "the bridge can revalidate the saved source")
        try expect(call.fields.flag("encrypted"), "the bridge receives the selected encrypted route")
        try expect(!FileManager.default.fileExists(atPath: attachment.text("path")), "temporary forward bytes are removed after confirmation")
        // An unsupported audio container is deliberately passed on as a document.
        let unsupported = ForwardFlow()
        model.answer = { call in
            switch call.op {
            case "parts": return ["encrypted": true, "parts": []]
            case "begin_transfer": return ["transfer": 4]
            case "forward_fetch": try Data("caff-generated".utf8).write(to: URL(fileURLWithPath: call.fields.text("to"))); return [:]
            case "forward_file":
                attachment = call.fields.row("file")!
                outbox.forwarding.settle([["request": 21, "state": "confirmed"]])
                return ["request": 21]
            default: throw Engine.Refused(code: "question")
            }
        }
        unsupported.configure(model: model, outbox: outbox, message: message, files: [], text: nil)
        unsupported.press("sealed", encrypted: true)
        try await until { unsupported.state("sealed") == .sent }
        try expect(!attachment.flag("voice") && attachment.text("mime") == "application/octet-stream", "unknown voice containers keep a document fallback")
        let privateFlow = ForwardFlow()
        let before = model.calls.count
        model.answer = { call in
            switch call.op {
            case "parts": return ["encrypted": true, "parts": []]
            case "begin_transfer": return ["transfer": 5]
            case "forward_fetch":
                try ogg().write(to: URL(fileURLWithPath: call.fields.text("to")))
                model.hidden = true
                return [:]
            default: throw Engine.Refused(code: "question")
            }
        }
        privateFlow.configure(model: model, outbox: outbox, message: message, files: [], text: nil)
        privateFlow.press("sealed", encrypted: true)
        try await until { privateFlow.state("sealed") == .refused }
        try expect(!model.calls.dropFirst(before).contains { $0.op == "forward_file" }, "locking during a download cannot submit private bytes")
        let files = try FileManager.default.contentsOfDirectory(atPath: directory.path)
        try expect(files == ["forwarding"], "privacy interruption also removes staging files")
        model.hidden = false
        let text = Message(["id": "text", "thread": "source", "body": "Generated text"], me: "100")
        let copied = ForwardFlow()
        model.answer = { call in
            if call.op == "forward" {
                outbox.forwarding.settle([["request": 22, "state": "failed", "reason": "unknown_message"]])
                return ["request": 22]
            }
            if call.op == "forward_text" {
                outbox.forwarding.settle([["request": 23, "state": "confirmed"]])
                return ["request": 23]
            }
            throw Engine.Refused(code: "question")
        }
        copied.configure(model: model, outbox: outbox, message: text, files: [], text: nil)
        copied.press("plain", encrypted: false)
        try await until { copied.state("plain") == .sent }
        let textCall = model.calls.last!
        try expect(textCall.op == "forward_text" && textCall.fields.text("text") == text.body, "server failure falls back through the forward-specific text boundary")
        try expect(textCall.fields["encrypted"] as? Bool == false, "the plaintext copy still carries its explicit route")
        var filesSent: [Row] = []
        let mixed = ForwardFlow()
        model.answer = { call in
            switch call.op {
            case "parts": return ["encrypted": false, "parts": [
                ["token": 31, "kind": "Voice", "name": "clip.ogg"], ["token": 32, "kind": "Document", "name": "notes.txt"]]]
            case "begin_transfer": return ["transfer": 6]
            case "forward_fetch":
                let bytes = call.fields.number("token") == 31 ? ogg() : Data("Generated document".utf8)
                try bytes.write(to: URL(fileURLWithPath: call.fields.text("to"))); return [:]
            case "forward_file":
                filesSent.append(call.fields.row("file")!)
                let id = 30 + filesSent.count
                outbox.forwarding.settle([["request": id, "state": "confirmed"]])
                return ["request": id]
            default: throw Engine.Refused(code: "question")
            }
        }
        mixed.configure(model: model, outbox: outbox, message: message, files: [], text: nil)
        mixed.press("sealed", encrypted: true)
        try await until { mixed.state("sealed") == .sent }
        try expect(filesSent.count == 2 && filesSent[0].flag("voice") && !filesSent[1].flag("voice"), "a mixed ordinary message forwards every part with its own media kind")
        try expect(filesSent[1].text("name") == "notes.txt", "documents preserve the original useful filename")
        let reopened = ForwardFlow()
        reopened.configure(model: model, outbox: outbox, message: text, files: [], text: nil)
        outbox.forwarding.open(directory)
        let count = model.calls.count
        reopened.press("sealed", encrypted: true)
        try await until { reopened.state("sealed") == .refused }
        try expect(model.calls.count == count, "reopening the outbox invalidates a previous forward sheet even for the same account")
    }
}
