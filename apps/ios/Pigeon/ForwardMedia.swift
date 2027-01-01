import Foundation

/// Preparation for forwards uses original bytes, including Android's Ogg/Opus voice messages.
@MainActor enum ForwardMedia {
    static func prepare(_ index: Int, encrypted: Bool, message: Message?, files: [URL], asFiles: Bool = false,
                        caption: String = "", model: Model, outbox: Outbox, current: () -> Bool) async throws -> ForwardFlow.Prepared {
        var allocated: [URL] = []
        var retained = false
        defer { if !retained { for url in allocated { try? FileManager.default.removeItem(at: url) } } }
        func room(_ ending: String) -> URL? {
            guard let url = outbox.place(ending) else { return nil }
            allocated.append(url)
            return url
        }
        let source: URL
        var facts: Row = [:]
        var mediaKind = message?.kind
        var originalName = ""
        if let message {
            guard current() else { throw ForwardFlow.Trouble(words: "Connection changed.") }
            facts = try await model.ask("parts", ["message": message.id], in: message.thread)
            guard current() else { throw ForwardFlow.Trouble(words: "Connection changed.") }
            let parts = facts.rows("parts"), sealed = facts.flag("encrypted")
            guard sealed ? index == 0 : parts.indices.contains(index), let to = room("tmp") else {
                throw ForwardFlow.Trouble(words: "This file isn’t available right now.")
            }
            let owner = model.account ?? "", inbox = model.inbox, session = model.session ?? 0
            let transfer = try await model.ask("begin_transfer").number("transfer")
            guard transfer > 0 else { throw ForwardFlow.Trouble(words: "Couldn’t open the file.") }
            defer {
                // This only releases the local transfer handle. Bind cleanup to the old context even during a switch.
                _ = Engine.now(["op": "chat", "session": session, "inbox": inbox, "account": owner, "thread": message.thread,
                    "ask": ["end_transfer": ["transfer": transfer]]])
            }
            guard current() else { throw ForwardFlow.Trouble(words: "Connection changed.") }
            let folder = to.deletingLastPathComponent()
            let freeSpace = (try? FileManager.default.attributesOfFileSystem(forPath: folder.path)[.systemFreeSize] as? NSNumber)?.int64Value ?? 200_000_000
            _ = try await model.ask("forward_fetch", ["message": message.id, "token": sealed ? 0 : parts[index].number("token"),
                "transfer": transfer, "directory": folder.path, "room": max(0, freeSpace - 64_000_000), "to": to.path], in: message.thread, slow: true)
            guard current() else { throw ForwardFlow.Trouble(words: "Connection changed.") }
            let named = parts.indices.contains(index) ? parts[index].text("name") : ""
            if parts.indices.contains(index), let kind = Kind(rawValue: parts[index].text("kind")) { mediaKind = kind }
            let shown = FileType.name(named, of: mediaKind ?? message.kind, at: to)
            originalName = shown
            guard let renamed = room(URL(fileURLWithPath: shown).pathExtension) else { throw ForwardFlow.Trouble(words: "Couldn’t open the file.") }
            try FileManager.default.moveItem(at: to, to: renamed)
            source = renamed
        } else {
            guard files.indices.contains(index) else { throw ForwardFlow.Trouble(words: "This file isn’t available right now.") }
            source = files[index]
        }
        guard current() else { throw ForwardFlow.Trouble(words: "Connection changed.") }
        let size = (try FileManager.default.attributesOfItem(atPath: source.path)[.size] as? Int) ?? 0
        let most = encrypted ? Maker.sealedMost : Maker.plainMost
        guard size > 0 else { throw ForwardFlow.Trouble(words: "This file is empty.", skip: true) }
        // Photos and videos can be resized by Maker. Plain documents and voice notes cannot.
        if size > most && (mediaKind == .document || mediaKind == .voice) {
            throw ForwardFlow.Trouble(words: "A file was left out because it is too large for this chat.", skip: true)
        }
        let file: OutFile
        if mediaKind == .voice {
            let handle = try FileHandle(forReadingFrom: source)
            defer { try? handle.close() }
            let format = ForwardVoice.format(try handle.read(upToCount: 65_536) ?? Data())
            let name = format.map { "Voice message." + $0.ending } ?? "Voice message." + (FileType.ending(source) ?? "bin")
            file = OutFile(path: source.path, name: name, mime: format?.mime ?? "application/octet-stream",
                shape: format == nil ? [] : ForwardVoice.shape(seconds: facts["seconds"] as? Double ?? 0, bars: facts["bars"] as? [Int] ?? []), voice: format != nil)
        } else if mediaKind == .sticker, FileType.ending(source) == "webp" {
            file = OutFile(path: source.path, name: "Sticker.webp", mime: "image/webp", sticker: encrypted)
        } else {
            do { file = try await Maker.file(source, encrypted: encrypted, asFile: asFiles || mediaKind == .document, room: room) }
            catch let error as Maker.Trouble { throw ForwardFlow.Trouble(words: error.words, skip: error.words.contains("too large")) }
        }
        var made = file
        if !originalName.isEmpty, mediaKind == .document || mediaKind == .audio {
            made.name = made.voice ? (originalName as NSString).deletingPathExtension + ".m4a" : originalName
        }
        if let message, mediaKind?.pictured == true { made.caption = message.body; if mediaKind == .gif && encrypted { made.gif = true } }
        if let thumbnail = made.thumbnail { allocated.append(URL(fileURLWithPath: thumbnail)) }
        if !caption.isEmpty {
            guard message == nil, files.count == 1, !asFiles, PhotoBatch.pictured(made) else {
                throw ForwardFlow.Trouble(words: "This format can’t include a caption. Review the file and share again.")
            }
            made.caption = caption
        }
        retained = true
        return ForwardFlow.Prepared(file: made, paths: allocated)
    }
}
