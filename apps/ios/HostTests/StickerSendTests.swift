#if STICKER_SEND_HOST
import Foundation

/// Synthetic files and fake app state, with the production Shelf actions, bridge adapter and preparation.
@main @MainActor enum StickerSendTests {
    // Two generated 512×384 RGBA frames, with transparency and distinct frame durations.
    static let webp = Data(base64Encoded: "UklGRoQAAABXRUJQVlA4WAoAAAASAAAA/wEAfwEAQU5JTQYAAAAAAAAAAABBTk1GKAAAAAAAAAAAAP8BAH8BAGQAAAJWUDhMDwAAAC//wV8QBxD9j4IFIqL/AQBBTk1GKAAAAAAAAAAAAP8BAH8BAJYAAAJWUDhMDwAAAC//wV8QBxDR/wIHIqL/AQA=")!
    private static let png = Data([0x89, 0x50, 0x4e, 0x47] + Array(repeating: 1, count: 28))
    private static var checks = 0, next = 0
    private struct Failed: Error { let words: String }
    private static func expect(_ condition: @autoclosure () throws -> Bool, _ words: String, line: Int = #line) throws {
        checks += 1
        if try !condition() { throw Failed(words: "Line \(line): \(words)") }
    }
    @MainActor private final class Fixture {
        let box: Outbox, model: Model, shelf: StickerSendShelf
        var consumed: [AttachmentReply?] = [], dismissed = false
        init(_ root: URL, encrypted: Bool = true) {
            StickerSendImageIO.reset()
            next += 1
            box = Outbox(root.appendingPathComponent("case-\(next)"))
            model = Model(box)
            shelf = StickerSendShelf(model, encrypted: encrypted)
            shelf.sent = { [unowned self] in consumed.append($0) }
            shelf.dismiss = { [unowned self] in dismissed = true }
        }
        var paths: [URL] { (try? FileManager.default.contentsOfDirectory(at: box.root, includingPropertiesForKeys: nil)) ?? [] }
        func catalog() async { shelf.send(.init(id: 42)); await shelf.stickerSending?.value }
        func recent() async { shelf.sendRecent(thread: "source", message: "original"); await shelf.stickerSending?.value }
        func empty() throws { try expect(box.items.isEmpty && consumed.isEmpty && !dismissed && paths.isEmpty, "abandoned picks neither send nor consume a reply and remove every file") }
    }
    private static func reply(_ id: String = "quoted", thread: String = "destination") -> AttachmentReply {
        AttachmentReply(thread: thread, id: id, name: "Synthetic sender", text: "Synthetic quote", selection: UUID())
    }
    private static func write(_ data: Data, for call: Model.Call) throws { try data.write(to: URL(fileURLWithPath: call.fields["to"] as! String)) }

    static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent("synthetic-stickers")
        try await plain(root)
        try await originals(root)
        try await catalogFallbacks(root)
        try await invalidFiles(root)
        try await lifetime(root)
        try await routingAndOwnership(root)
        print("Sticker sending: \(checks) offline production regression checks passed")
    }

    private static func plain(_ root: URL) async throws {
        let f = Fixture(root, encrypted: false), quote = reply()
        f.shelf.reply = quote
        await f.catalog()
        try expect(f.box.items.count == 1 && f.box.items[0].sticker == 42 && f.box.items[0].file == nil, "ordinary catalog picks retain the pending-action route")
        try expect(f.box.items[0].reply == quote.id && f.consumed.first! == quote, "plain catalog picks retain and consume their quote")
        f.shelf.reply = reply("recent-quote")
        await f.recent()
        try expect(f.box.items.last?.copied == ["source", "original"] && f.box.items.last?.reply == "recent-quote", "plain recent/favorite picks keep source and quote distinct")
        try expect(f.model.calls.isEmpty && f.model.reads == 0 && f.paths.isEmpty, "plain actions need no preparation or live route lookup")
    }

    private static func originals(_ root: URL) async throws {
        for catalog in [false, true] {
            let f = Fixture(root), quoted = reply()
            f.shelf.reply = quoted
            f.model.answer = { call in
                await Task.yield()
                f.shelf.reply = reply("new-choice")
                try write(webp, for: call)
            }
            if catalog { await f.catalog() } else { await f.recent() }
            try expect(f.box.items.count == 1 && f.dismissed && f.consumed.first! == quoted, "encrypted picks consume the captured selection only after admission")
            let item = f.box.items[0], file = item.file!
            try expect(item.reply == quoted.id && item.replyName == quoted.name && item.replyText == quoted.text, "encrypted file carries the original reply and quote")
            try expect(item.sticker == nil && item.copied == nil && file.sticker && !file.gif && !file.voice && !file.once, "encrypted picks are new sticker uploads with no catalog/copy or forwarding operation")
            try expect(file.mime == "image/webp" && file.name == "Sticker.webp" && file.width == 512 && file.height == 384, "file metadata matches the original sticker dimensions")
            try expect(try Data(contentsOf: URL(fileURLWithPath: file.path)) == webp, "animated WebP bytes survive without flattening or reencoding")
            try expect(f.paths.map(\.path) == [file.path] && file.path.hasSuffix(".webp"), "only the accepted outbox file remains with its proper extension")
            try expect(StickerSendImageIO.conversions == 0 && f.model.calls.count == 1 && f.model.calls[0].slow, "an original WebP needs one full-file read and no conversion")
            let call = f.model.calls[0]
            if catalog {
                try expect(call.operation == "sticker_picture" && call.fields["moving"] as? Bool == true && call.fields["sticker"] as? Int == 42, "catalog starts with its moving file")
            } else {
                try expect(call.operation == "sticker_file" && call.thread == "source" && call.fields["message"] as? String == "original", "recents and favorites read the full source sticker rather than a preview")
            }
            try expect(f.model.reads == 2, "destination is checked both before fetching and after preparing")
        }
    }

    private static func catalogFallbacks(_ root: URL) async throws {
        for mode in ["missing", "non-webp", "bad-webp", "oversize"] {
            let f = Fixture(root)
            var pictures = 0
            StickerSendImageIO.decoding = { _ in pictures += 1; return mode == "bad-webp" && pictures == 1 ? nil : .init(width: 320, height: 240) }
            f.model.answer = { call in
                if call.fields["moving"] as? Bool == true {
                    switch mode {
                    case "missing": try write(Data([1]), for: call); throw Failed(words: "No moving file")
                    case "non-webp": try write(png, for: call)
                    case "oversize": try write(Data(repeating: 1, count: StickerSend.mostBytes + 1), for: call)
                    default: try write(webp, for: call)
                    }
                } else { try write(webp, for: call) }
            }
            await f.catalog()
            try expect(f.box.items.count == 1 && f.model.calls.count == 2 && f.model.calls[1].fields["moving"] as? Bool == false, "unusable moving catalog files fall back to the catalog still")
            try expect(f.paths.count == 1 && StickerSendImageIO.conversions == 0, "fallback removes the failed moving file and preserves a WebP still directly")
        }
        let converted = Fixture(root)
        converted.model.answer = { call in try write(png, for: call) }
        await converted.catalog()
        try expect(converted.box.items.count == 1 && StickerSendImageIO.conversions == 1, "catalog stills use the available WebP encoder")
        try expect(converted.paths.count == 1 && (try Data(contentsOf: converted.paths[0])) == webp, "only converted WebP reaches the outbox")

        let unsupported = Fixture(root)
        unsupported.shelf.reply = reply()
        unsupported.model.answer = { call in try write(png, for: call) }
        StickerSendImageIO.conversion = { _, destination in
            try Data([1, 2]).write(to: destination)
            throw StickerSend.Trouble(words: "No WebP encoder")
        }
        await unsupported.catalog()
        try unsupported.empty()
        try expect(Toast.shown == ["No WebP encoder"] && unsupported.shelf.reply?.id == "quoted", "unsupported conversion reports a useful error and preserves the selection")
    }

    private static func invalidFiles(_ root: URL) async throws {
        for mode in ["png", "empty", "too-large", "zero-width", "too-wide", "unreadable", "read-failed"] {
            let f = Fixture(root)
            f.model.answer = { call in
                switch mode {
                case "png": try write(png, for: call)
                case "empty": try write(Data(), for: call)
                case "too-large": try write(Data(repeating: 1, count: StickerSend.mostBytes + 1), for: call)
                case "read-failed": try write(Data([1]), for: call); throw Failed(words: "Synthetic read failure")
                default: try write(webp, for: call)
                }
            }
            if mode == "zero-width" { StickerSendImageIO.dimensions = .init(width: 0, height: 240) }
            if mode == "too-wide" { StickerSendImageIO.dimensions = .init(width: 32_769, height: 240) }
            if mode == "unreadable" { StickerSendImageIO.dimensions = nil }
            await f.recent()
            try f.empty()
            try expect(StickerSendImageIO.conversions == 0, "recents cannot be silently replaced by a flattened or converted picture")
        }
        for index in [1, 2] {
            let f = Fixture(root)
            f.box.failPlace = index
            await f.recent()
            try f.empty()
        }
        let boundary = Fixture(root)
        boundary.model.answer = { call in try write(webp + Data(repeating: 0, count: StickerSend.mostBytes - webp.count), for: call) }
        await boundary.recent()
        try expect(boundary.box.items.count == 1 && boundary.paths.count == 1, "the exact encrypted small-file size limit is accepted")
        let badConversion = Fixture(root)
        badConversion.model.answer = { call in try write(png, for: call) }
        StickerSendImageIO.conversion = { _, destination in try png.write(to: destination) }
        await badConversion.catalog()
        try badConversion.empty()
    }

    private static func lifetime(_ root: URL) async throws {
        for change in ["owner", "generation", "session", "locked", "disabled", "unavailable", "outbox", "context", "cancel"] {
            let f = Fixture(root)
            f.shelf.reply = reply()
            f.model.answer = { call in
                try write(webp, for: call)
                await Task.yield()
                switch change {
                case "owner": f.model.account = "another-synthetic-owner"
                case "generation": f.model.accountGeneration += 1
                case "session": f.model.session = 18
                case "locked": f.model.hidden = true
                case "disabled": f.model.sendingAllowed = false
                case "unavailable": f.model.available = false
                case "outbox": f.model.outbox = Outbox(root.appendingPathComponent("replacement"))
                case "context": f.box.forwarding.context += 1
                default: f.shelf.stickerSending?.cancel()
                }
            }
            await f.recent()
            try f.empty()
            try expect(f.shelf.reply?.id == "quoted" && Toast.shown.isEmpty, "late state changes preserve the draft without leaking old-account errors")
        }
        let beforeStart = Fixture(root)
        beforeStart.shelf.send(.init(id: 42))
        beforeStart.model.accountGeneration += 1
        await beforeStart.shelf.stickerSending?.value
        try beforeStart.empty()
        try expect(beforeStart.model.calls.isEmpty, "the account is frozen at the tap, before the task begins")

        for phase in ["route", "decode", "convert", "last-route"] {
            let f = Fixture(root)
            switch phase {
            case "route", "last-route":
                f.model.information = { count in
                    await Task.yield()
                    if count == (phase == "route" ? 1 : 2) { f.model.hidden = true }
                    return 2
                }
            case "decode": StickerSendImageIO.decoding = { _ in await Task.yield(); f.model.hidden = true; return .init(width: 320, height: 240) }
            default:
                f.model.answer = { call in try write(png, for: call) }
                StickerSendImageIO.conversion = { _, destination in try webp.write(to: destination); await Task.yield(); f.model.hidden = true }
            }
            await f.catalog()
            try f.empty()
        }
        let roundTrip = Fixture(root)
        roundTrip.model.answer = { call in
            try write(webp, for: call)
            roundTrip.model.hidden = true
            roundTrip.shelf.stickerSending?.cancel() // The production onChange lock hook.
            await Task.yield()
            roundTrip.model.hidden = false
        }
        await roundTrip.recent()
        try roundTrip.empty()
    }

    private static func routingAndOwnership(_ root: URL) async throws {
        for kind in [0, 1, 3, 4] {
            let f = Fixture(root)
            f.model.route = kind
            await f.catalog()
            try f.empty()
            try expect(f.model.calls.isEmpty, "an encrypted picker never prepares for a different destination route")
        }
        let changed = Fixture(root)
        changed.model.information = { count in count == 1 ? 2 : 1 }
        await changed.recent()
        try changed.empty()
        let unknown = Fixture(root)
        unknown.model.information = { _ in nil }
        await unknown.recent()
        try unknown.empty()
        try expect(Toast.shown.count == 1, "a failed route lookup leaves an actionable error")
        let refused = Fixture(root)
        refused.box.accepts = false
        await refused.recent()
        try refused.empty()
        let double = Fixture(root)
        double.shelf.send(.init(id: 42))
        double.shelf.sendRecent(thread: "source", message: "original")
        await double.shelf.stickerSending?.value
        try expect(double.box.items.count == 1 && double.model.calls.count == 1, "a second tap cannot create a concurrent upload")
        let wrongReply = Fixture(root)
        wrongReply.shelf.reply = reply(thread: "other-room")
        await wrongReply.recent()
        try expect(wrongReply.box.items.first?.reply == nil, "a reply cannot be attached across destination chats")
    }
}
#endif
