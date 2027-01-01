import Foundation

// Linux supplies observation and unrelated composer collaborators; persistence and Draft are production code.
protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> { var wrappedValue: Value }
enum MessageBox { final class Hand {} }
struct Message {
    let id: String
    var thread = "room"
    var own = false
    var senderName: String? = "Synthetic sender"
    var short = "Synthetic quote"
    var body = "Synthetic edit"
}
@MainActor final class Model {
    var sendingAllowed = false
    func ask(_ operation: String, _ fields: [String: Bool], in thread: String) async throws -> Bool {
        precondition(operation == "composing")
        return true
    }
}

@main @MainActor enum KeepTests {
    private static var checks = 0
    private struct Failed: Error { let message: String }

    private static func check(_ value: @autoclosure () throws -> Bool, _ why: String, line: UInt = #line) throws {
        checks += 1
        if try !value() { throw Failed(message: "KeepTests:\(line): \(why)") }
    }

    private final class Disk {
        var cannotRead = false, cannotWrite = false
        var reads = 0, writes = 0
        var written: [URL] = []
        var files: Keep.Files {
            Keep.Files(read: { file in
                self.reads += 1
                if self.cannotRead { throw CocoaError(.fileReadNoPermission) }
                return try Keep.Files().read(file)
            }, write: { data, file in
                self.writes += 1
                if self.cannotWrite { throw CocoaError(.fileWriteOutOfSpace) }
                try Keep.Files().write(data, file)
                self.written.append(file)
            })
        }
    }

    static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        try legacyAndMissing(root)
        try unreadableAndCorrupt(root)
        try recoveryMerges(root)
        try writeAndEncodingFailures(root)
        try accountBoundaries(root)
        try composerRecovery(root)
        try await delayedWrites(root)
        print("Keep and Draft: \(checks) offline production regression checks passed")
    }

    private static func folder(_ root: URL, _ name: String) throws -> URL {
        let result = root.appendingPathComponent(name, isDirectory: true)
        try FileManager.default.createDirectory(at: result, withIntermediateDirectories: true)
        return result
    }

    private static func path(_ folder: URL) -> URL { folder.appendingPathComponent("keep.json") }
    private static func read(_ folder: URL) throws -> Keep.Saved {
        try JSONDecoder().decode(Keep.Saved.self, from: Data(contentsOf: path(folder)))
    }
    private static func put(_ saved: Keep.Saved, _ folder: URL) throws {
        try JSONEncoder().encode(saved).write(to: path(folder))
    }

    private static func fixture() -> Keep.Saved {
        var saved = Keep.Saved()
        saved.offeredRestore = true
        saved.drafts = ["room": .init(text: "Saved words", mentions: [.init(person: "42", at: 0, length: 5)], reply: "quote"),
                        "other": .init(text: "Another chat", reply: "other-quote")]
        saved.muted = ["room": -1, "other": 1_900_000_000]
        saved.mentionsWhenMuted = ["room": true]
        saved.emoji = ["room": "🙂"]
        saved.themes = ["room": 7]; saved.serverThemes = ["room": 8]
        saved.colors = ["other": 12]; saved.photos = ["other": "private.jpg"]
        saved.searches = ["saved search"]; saved.recentChats = ["room", "other"]
        saved.stickerFavorites = [["sticker", "19"]]
        saved.toldUntil = 1_800_000_000; saved.toldId = "notice"
        saved.noticeRow = 77; saved.noticeSince = 70
        saved.photoSaves = AutoSave.Queue(account: "synthetic", since: 17)
        return saved
    }

    private static func legacyAndMissing(_ root: URL) throws {
        let directory = try folder(root, "legacy"), disk = Disk(), keep = Keep(files: disk.files)
        keep.open(directory)
        try check(keep.problem == nil && !keep.dirty && keep.saved == Keep.Saved(), "a definitely absent file starts clean")
        keep.write()
        try check(disk.writes == 0, "opening and flushing a clean store never creates an empty file")
        let legacy = Data(#"{"drafts":{"room":{"text":"old version","mentions":[],"reply":"reply"}},"searches":["old"],"muted":{"room":-1}}"#.utf8)
        try legacy.write(to: path(directory))
        keep.close(); keep.open(directory)
        try check(keep.draft("room")?.reply == "reply" && keep.saved.recentChats == nil, "older files decode without the optional recent chats field")
        keep.change { $0.recentChats = ["room"]; $0.offeredRestore = true }
        keep.close()
        let stored = try read(directory)
        try check(stored.drafts?["room"]?.text == "old version" && stored.muted?["room"] == -1, "closing flushes pending changes while retaining old drafts and mutes")
        try check(stored.searches == ["old"] && stored.recentChats == ["room"] && stored.offeredRestore == true, "search history, recent chats and restore settings round-trip together")
        keep.open(directory)
        let writes = disk.writes
        keep.change { $0.searches = ["old"] }
        keep.write(); keep.close()
        try check(disk.writes == writes, "unchanged edits and clean account closure do not rewrite storage")
    }

    private static func unreadableAndCorrupt(_ root: URL) throws {
        for bytes in [Data("{invalid json".utf8), Data(#"{"drafts":"wrong type"}"#.utf8)] {
            let directory = try folder(root, UUID().uuidString), disk = Disk(), keep = Keep(files: disk.files)
            try bytes.write(to: path(directory))
            keep.open(directory)
            try check(keep.problem == .reading && !keep.dirty, "a decode failure reports an unreadable existing store")
            keep.setDraft(.init(text: "Still typing"), "room")
            keep.write(); keep.retry(); keep.close()
            try check(disk.writes == 0 && Data(contentsOf: path(directory)) == bytes, "no lifecycle flush or retry overwrites corrupt existing bytes")
            try check(keep.problem == nil && keep.saved == Keep.Saved(), "closing clears private contents and the retired account's warning")
            Keep.forget(directory)
        }
        let directory = try folder(root, "read-errors"), disk = Disk(), keep = Keep(files: disk.files)
        try put(fixture(), directory)
        disk.cannotRead = true
        keep.open(directory)
        try check(keep.problem == .reading, "file protection or permission failure is not treated as a missing file")
        keep.setDraft(.init(text: "Unsaved locally"), "new")
        keep.write()
        try check(keep.dirty && disk.writes == 0, "an unreadable store retains local edits and blocks writes")
        disk.cannotRead = false
        try FileManager.default.removeItem(at: path(directory))
        keep.retry()
        try check(keep.problem == .reading && disk.writes == 0, "a previously unreadable file becoming absent cannot authorize replacement")
        try put(fixture(), directory)
        keep.retry()
        try check(!keep.dirty && keep.problem == nil && keep.draft("new")?.text == "Unsaved locally", "a later successful read permits merging and saving")
        keep.close()

        let linkDirectory = try folder(root, "broken-link"), linkKeep = Keep()
        try FileManager.default.createSymbolicLink(at: path(linkDirectory), withDestinationURL: linkDirectory.appendingPathComponent("missing"))
        linkKeep.open(linkDirectory)
        linkKeep.setDraft(.init(text: "do not replace"), "room"); linkKeep.write()
        try check(linkKeep.problem == .reading, "a broken symlink is an unreadable existing file")
        try check(try FileManager.default.destinationOfSymbolicLink(atPath: path(linkDirectory).path).hasSuffix("missing"), "failed reads preserve an existing symlink")
        linkKeep.close(); Keep.forget(linkDirectory)
    }

    private static func recoveryMerges(_ root: URL) throws {
        let directory = try folder(root, "merging"), disk = Disk(), keep = Keep(files: disk.files)
        let original = fixture()
        try put(original, directory)
        disk.cannotRead = true
        keep.open(directory)
        let local = Keep.Draft(text: "New @name", mentions: [.init(person: "91", at: 4, length: 5)], reply: "new-quote")
        keep.setDraft(local, "room")
        keep.setDraft(.init(text: "typed then cleared"), "other")
        keep.setDraft(.init(), "other")
        keep.mute("new", until: -1)
        keep.change { $0.recentChats = ["new"]; $0.toldId = "new-notice" }
        keep.write()
        try check(try read(directory) == original, "all disk fields remain untouched until a successful read")
        disk.cannotRead = false
        keep.retry()
        var expected = original
        expected.drafts?["room"] = local; expected.drafts?["other"] = nil
        expected.muted?["new"] = -1; expected.recentChats = ["new"]; expected.toldId = "new-notice"
        try check(try read(directory) == expected, "recovery overlays changed fields and individual dictionary entries, including explicit deletions")
        try check(!keep.dirty && keep.problem == nil && keep.saved == expected, "only successful persistence clears dirty state and the warning")
        try check(keep.saved.drafts?["room"]?.mentions == local.mentions && keep.saved.drafts?["room"]?.reply == local.reply, "mention UTF-16 ranges and unresolved replies survive recovery")
        try check(keep.saved.muted?["room"] == -1 && keep.saved.muted?["other"] == original.muted?["other"], "changing a new mute does not erase existing per-chat settings")
        keep.close()
    }

    private static func writeAndEncodingFailures(_ root: URL) throws {
        let directory = try folder(root, "write-failure"), disk = Disk(), keep = Keep(files: disk.files)
        let original = fixture()
        try put(original, directory)
        keep.open(directory)
        disk.cannotWrite = true
        keep.setDraft(.init(text: "first failed change"), "room"); keep.write()
        try check(keep.dirty && keep.problem == .writing, "disk-full failures remain dirty and actionable")
        try check(try read(directory) == original, "a failed write leaves existing draft and settings intact")
        keep.setDraft(.init(text: "newest failed change", reply: "new reply"), "room"); keep.retry()
        try check(keep.draft("room")?.text == "newest failed change" && keep.dirty, "further typing supersedes the failed snapshot without clearing its error")
        disk.cannotWrite = false
        keep.retry()
        var expected = original; expected.drafts?["room"] = .init(text: "newest failed change", reply: "new reply")
        try check(try read(directory) == expected, "retry saves the newest draft and every unchanged setting")
        try check(!keep.dirty && keep.problem == nil, "a confirmed write clears failure state")
        let writes = disk.writes
        keep.mute("bad-number", until: .infinity); keep.write()
        try check(keep.dirty && keep.problem == .writing && disk.writes == writes, "encoding failure is reported and never reaches the file writer")
        keep.mute("bad-number", until: nil); keep.retry()
        try check(!keep.dirty && keep.problem == nil, "a corrected value makes an encoding failure retryable")
        keep.close()
    }

    private static func accountBoundaries(_ root: URL) throws {
        let first = try folder(root, "account-a"), second = try folder(root, "account-b"), disk = Disk()
        try put(fixture(), first)
        var retiring: Keep? = Keep(files: disk.files)
        retiring!.open(first)
        disk.cannotWrite = true
        retiring!.setDraft(.init(text: "Failed before switching"), "room"); retiring!.write(); retiring!.close()
        retiring = nil
        let keep = Keep(files: disk.files)
        keep.open(second)
        try check(keep.draft("room") == nil && keep.problem == nil && !keep.dirty, "a new account never sees another account's pending draft or warning")
        keep.setDraft(.init(text: "Account B"), "room"); keep.write()
        keep.open(first)
        try check(keep.draft("room")?.text == "Failed before switching" && keep.dirty && keep.problem == .writing, "failed changes survive both account replacement and reopening")
        disk.cannotWrite = false
        keep.retry()
        try check(try read(first).drafts?["room"]?.text == "Failed before switching", "retry writes only the reopened account's draft")
        keep.open(second)
        try check(try read(second).drafts?["room"]?.text == "Account B", "the second account retains its independent failed changes")
        disk.cannotWrite = true
        keep.setDraft(.init(text: "must be forgotten"), "room"); keep.close()
        Keep.forget(second)
        disk.cannotWrite = false
        keep.open(second)
        try check(keep.draft("room")?.text == "Account B" && !keep.dirty, "explicit account removal can revoke retained in-memory changes")
        disk.cannotWrite = true
        keep.setDraft(.init(text: "old directory"), "room"); keep.close()
        try FileManager.default.moveItem(at: second, to: root.appendingPathComponent("retired-account-b"))
        try FileManager.default.createDirectory(at: second, withIntermediateDirectories: true)
        disk.cannotWrite = false
        keep.open(second)
        try check(keep.draft("room") == nil && !keep.dirty, "a recreated account folder cannot resurrect retained contents")
        keep.close()
    }

    private static func composerRecovery(_ root: URL) throws {
        let directory = try folder(root, "composer"), disk = Disk(), keep = Keep(files: disk.files), draft = Draft()
        try put(fixture(), directory)
        disk.cannotRead = true
        keep.open(directory)
        draft.load(keep, "room"); draft.save(keep, "room")
        try check(!keep.dirty && disk.writes == 0, "an empty composer after a failed launch read never schedules deletion")
        let revision = keep.readRevision
        disk.cannotRead = false
        keep.retry()
        try check(keep.readRevision > revision, "a recovered read publishes a restoration hook")
        draft.load(keep, "room")
        try check(draft.text == "Saved words" && draft.mentions == fixture().drafts?["room"]?.mentions, "retry restores an untouched open composer's text and mention ranges")
        try check(draft.attachmentReply(in: "room")?.id == "quote", "retry restores an unresolved reply target")
        draft.edit(Message(id: "edit")); draft.text = "edit in progress"; draft.save(keep, "room")
        try check(keep.draft("room") == fixture().drafts?["room"], "editing a message persists the pre-edit draft instead of the edit body")
        draft.stopEditing()
        try check(draft.text == "Saved words" && draft.attachmentReply(in: "room")?.id == "quote", "canceling editing retains the original words and reply")
        draft.clear(); draft.save(keep, "room"); keep.write()
        try check(try read(directory).drafts?["room"] == nil, "a genuinely consumed or cleared draft persists deletion")
        draft.reply(to: Message(id: "chosen reply")); draft.load(keep, "room"); draft.save(keep, "room")
        try check(keep.draft("room")?.reply == "chosen reply", "restoration never overwrites a locally selected reply-only draft")
        let other = try folder(root, "composer-other"), next = Keep()
        next.open(other)
        draft.text = "retired composer"; draft.save(next, "room")
        try check(next.draft("room") == nil, "a retiring composer cannot save to a replacement account Keep")
        keep.close(); keep.open(other)
        draft.save(keep, "room")
        try check(keep.draft("room") == nil, "reopening the same Keep invalidates the prior composer's scope")
        draft.save(keep, "another-room")
        try check(keep.draft("another-room") == nil, "a composer cannot spill into another thread")
        keep.close(); next.close()

        let localDirectory = try folder(root, "composer-local"), localDisk = Disk(), localKeep = Keep(files: localDisk.files), local = Draft()
        try put(fixture(), localDirectory)
        localDisk.cannotRead = true
        localKeep.open(localDirectory); local.load(localKeep, "room")
        local.text = "Typed while locked"; local.mentions = [.init(person: "1", at: 0, length: 5)]
        local.reply(to: Message(id: "new-target")); local.save(localKeep, "room")
        localDisk.cannotRead = false
        localKeep.retry(); local.load(localKeep, "room")
        try check(local.text == "Typed while locked" && local.replying?.id == "new-target", "late restoration preserves newer local input")
        try check(try read(localDirectory).drafts?["room"] == .init(text: local.text, mentions: local.mentions, reply: "new-target"), "typed text, mentions and reply all persist after recovery")
        localKeep.close()
    }

    private static func delayedWrites(_ root: URL) async throws {
        let first = try folder(root, "debounce-a"), second = try folder(root, "debounce-b"), disk = Disk(), keep = Keep(files: disk.files)
        keep.open(first)
        disk.cannotWrite = true
        keep.setDraft(.init(text: "Retain after debounce"), "room")
        try await Task.sleep(nanoseconds: 450_000_000)
        try check(keep.dirty && keep.problem == .writing, "the actual debounced write exposes failure without losing dirty state")
        keep.setDraft(.init(text: "Latest account A"), "room")
        keep.open(second)
        disk.cannotWrite = false
        try await Task.sleep(nanoseconds: 450_000_000)
        try check(!FileManager.default.fileExists(atPath: path(second).path) && disk.written.isEmpty, "a canceled pending save never writes an old draft into the next account")
        keep.open(first)
        try check(try read(first).drafts?["room"]?.text == "Latest account A", "reopening retries the latest retained draft after a failed flush")
        keep.close()
        keep.setDraft(.init(text: "late callback"), "room")
        try check(keep.saved == Keep.Saved() && !keep.dirty, "a closed store ignores late composer callbacks")
    }
}
