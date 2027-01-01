import Foundation

@main enum IncomingShareTests {
    static func main() async throws {
        let fm = FileManager.default, folder = fm.temporaryDirectory
        let staged = folder.appendingPathComponent("pigeon-incoming")
        try fm.createDirectory(at: staged, withIntermediateDirectories: true)
        let stale = staged.appendingPathComponent("previous")
        try Data([0]).write(to: stale)
        IncomingShare.prepare()
        precondition(!fm.fileExists(atPath: stale.path))
        func empty() -> Bool { ((try? fm.contentsOfDirectory(atPath: staged.path)) ?? []).isEmpty }
        let text = try IncomingShare(text: " https://example.org\n", generation: 8)
        precondition(text.text == "https://example.org" && text.files.isEmpty && text.generation == 8)
        let full = String(repeating: "🐦", count: 5_000)
        precondition(IncomingShare.cleanText(full) == full)
        for raw in ["", " \n\t", "\u{0}ok", full + "x"] { precondition(IncomingShare.cleanText(raw) == nil) }

        let original = folder.appendingPathComponent("sample.png")
        let payload = Data(repeating: 17, count: 1_050_000)
        try payload.write(to: original)
        let link = folder.appendingPathComponent("alias")
        try fm.createSymbolicLink(at: link, withDestinationURL: original)
        let large = folder.appendingPathComponent("huge")
        try Data([1]).write(to: large)
        let handle = try FileHandle(forWritingTo: large)
        try handle.truncate(atOffset: 100_000_001)
        try handle.close()

        func refuse(_ source: IncomingShare.Source, count: Int = 2) {
            do {
                _ = try IncomingShare(count: count, generation: 7) { $0 == 0 ? .bytes(Data([1]), "first") : source }
                fatalError("Accepted an invalid selection")
            } catch { precondition(error is IncomingShare.Failure && empty()) }
        }
        for count in [-1, 0, 31] { refuse(.bytes(Data([1]), "x"), count: count) }
        for name in ["", " ", ".", "..", "file/inside", "..\\source", "bad:name", "null\0", "line\nbreak", String(repeating: "x", count: 256)] {
            refuse(.bytes(Data([42]), name))
        }
        refuse(.bytes(Data(), "empty"))
        refuse(.document(folder))
        refuse(.document(link))
        refuse(.document(large))
        refuse(.shortcut(original, "../original"))
        refuse(.document(URL(string: "https://example.org/no-download")!))
        do {
            let share = try IncomingShare(count: 1, generation: 9, caption: "  A caption\n") { _ in .document(original) }
            precondition(share.text == nil && share.caption == "A caption")
        }
        for (count, words) in [(1, full + "x"), (2, "Caption")] {
            do {
                _ = try IncomingShare(count: count, generation: 9, caption: words) { _ in fatalError("Invalid caption should fail before opening files") }
                fatalError("Accepted invalid caption")
            } catch IncomingShare.Failure.caption { precondition(empty()) }
        }
        do {
            let share = try IncomingShare(count: 30, generation: 42) { index in
                switch index {
                case 0: return .document(original)
                case 1: return .shortcut(original, "sample.png")
                default: return .bytes(Data([UInt8(index)]), "sample.png")
                }
            }
            precondition(share.generation == 42 && share.text == nil && Set(share.files).count == 30)
            for (index, file) in share.files.enumerated() {
                let bytes = try Data(contentsOf: file)
                precondition(file.lastPathComponent == "sample.png" && file != original)
                precondition(bytes == (index < 2 ? payload : Data([UInt8(index)])))
            }
        }
        let unchanged = try Data(contentsOf: original)
        precondition(empty() && unchanged == payload)
        let cancellation = Task.detached {
            try IncomingShare(count: 2, generation: 9) { _ in
                withUnsafeCurrentTask { $0?.cancel() }
                return .bytes(Data([42]), "file")
            }
        }
        do { _ = try await cancellation.value; fatalError("Imported after cancellation") }
        catch is CancellationError { precondition(empty()) }
        print("Incoming shares passed UTF-8 limits, file validation, 30-item order, duplicate names, cancellation and cleanup")
    }
}
