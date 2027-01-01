import Foundation

@main enum SoundNoteMakerTests {
    static func check(_ value: Bool, _ words: String) { precondition(value, words) }

    @MainActor static func main() async throws {
        let manager = FileManager.default
        let folder = manager.temporaryDirectory.appendingPathComponent("pigeon-sound-maker-" + UUID().uuidString)
        try manager.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: folder) }
        var reserved: [URL] = []
        func room(_ ending: String) -> URL? {
            let file = folder.appendingPathComponent(UUID().uuidString).appendingPathExtension(ending)
            reserved.append(file)
            return file
        }
        let source = folder.appendingPathComponent("Chosen song.wav"), original = Data("original synthetic audio bytes".utf8)
        try original.write(to: source)
        SoundNoteExport.result = [3, 10, 100, 20]
        let voice = try await Maker.file(source, encrypted: true, room: room)
        check(voice.voice && voice.mime == "audio/mp4" && voice.name == "Chosen song.m4a", "encrypted picked audio becomes a named AAC voice message")
        check(voice.shape == [3, 10, 100, 20] && URL(fileURLWithPath: voice.path).pathExtension == "m4a", "voice duration and bars reach OutFile")
        check(Maker.conversions == ["audio"], "only the audio path ran")
        check(try Data(contentsOf: source) == original, "successful conversion never changes the picked source")

        Maker.conversions = []
        let explicit = try await Maker.file(source, encrypted: true, asFile: true, room: room)
        check(!explicit.voice && explicit.shape.isEmpty && explicit.mime == "application/octet-stream", "explicit Send as file remains a file")
        check(try explicit.name == source.lastPathComponent && Data(contentsOf: URL(fileURLWithPath: explicit.path)) == original, "explicit file retains the complete original bytes and filename")
        let plain = try await Maker.file(source, encrypted: false, room: room)
        check(!plain.voice && plain.shape.isEmpty && plain.mime == "audio/wav", "ordinary plain audio keeps its MIME and bytes")
        check(Maker.conversions.isEmpty, "plain sends and explicit file sends do not attempt conversion")

        SoundNoteExport.result = nil
        let fallback = try await Maker.file(source, encrypted: true, room: room)
        check(try !fallback.voice && fallback.mime == "application/octet-stream" && fallback.name == source.lastPathComponent
              && Data(contentsOf: URL(fileURLWithPath: fallback.path)) == original, "unsupported or oversized conversion falls back to the original file")
        check(!manager.fileExists(atPath: reserved.last!.path) && manager.fileExists(atPath: fallback.path), "failed conversion has no sendable partial audio")
        let noAudioRoom = try await Maker.file(source, encrypted: true, room: { ending in ending == "m4a" ? nil : room(ending) })
        check(!noAudioRoom.voice && noAudioRoom.mime == "application/octet-stream", "a missing conversion allocation still permits the original file")

        SoundNoteExport.cancel = true
        let beforeCancel = reserved.count
        do { _ = try await Maker.file(source, encrypted: true, room: room); preconditionFailure("cancelled conversion became an original-file send") }
        catch is CancellationError {}
        check(reserved.dropFirst(beforeCancel).allSatisfy { !manager.fileExists(atPath: $0.path) }, "cancelled preparation leaves no output")
        SoundNoteExport.cancel = false
        let cancelled = Task { @MainActor in
            withUnsafeCurrentTask { $0?.cancel() }
            return try await Maker.file(source, encrypted: true, room: room)
        }
        let beforeStart = reserved.count
        do { _ = try await cancelled.value; preconditionFailure("cancelled entry was accepted") } catch is CancellationError {}
        check(reserved.count == beforeStart, "cancellation before entry allocates nothing")

        let large = folder.appendingPathComponent("Large lossless.wav")
        check(manager.createFile(atPath: large.path, contents: Data([1])), "create sparse large-input fixture")
        let handle = try FileHandle(forWritingTo: large)
        try handle.truncate(atOffset: UInt64(Maker.sealedMost + 1))
        try handle.close()
        SoundNoteExport.result = [2, 50]
        check(try await Maker.file(large, encrypted: true, room: room).voice, "a large lossless source may shrink before original-file limits are checked")
        SoundNoteExport.result = nil
        do { _ = try await Maker.file(large, encrypted: true, room: room); preconditionFailure("original file cap bypassed after conversion failure") }
        catch let error as Maker.Trouble { check(error.words.contains("too large"), "oversized original uses the existing refusal") }
        check(try Data(contentsOf: source) == original, "all fallback and cancellation paths leave the picker source intact")
        print("SoundNote Maker.file: encrypted conversion, original fallback, Send as file, plain sends, room failure, size limits and cancellation passed")
    }
}
