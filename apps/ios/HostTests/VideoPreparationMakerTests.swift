import Foundation

@main enum VideoPreparationMakerTests {
    static func main() async throws {
        let manager = FileManager.default
        let work = manager.temporaryDirectory.appendingPathComponent("pigeon-maker-video-" + UUID().uuidString)
        try manager.createDirectory(at: work, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: work) }
        for failure in ["unreadable", "protected", "sourceTooLarge", "sourceTooLong", "unsupported", "tooLarge", "invalidOutput", "storage", "unknown"] {
            let output = work.appendingPathComponent("output.mp4")
            do {
                _ = try await Maker.video(work.appendingPathComponent(failure), to: output, most: 25_000_000)
                preconditionFailure("a preparation failure cannot become an outgoing file")
            } catch let error as Maker.Trouble {
                precondition(!error.words.contains("PRIVATE"), "underlying errors cannot disclose a picked path")
                if failure == "storage" { precondition(error.words.contains("storage")) }
                if failure == "sourceTooLong" { precondition(error.words.contains("30 minutes")) }
                if failure == "unreadable" { precondition(error.words.contains("read")) }
                if failure == "tooLarge" { precondition(error.words.contains("file limit")) }
            }
            precondition(!manager.fileExists(atPath: output.path), "failure must not leave a sendable file")
        }
        let output = work.appendingPathComponent("output.mp4")
        let file = try await Maker.video(work.appendingPathComponent("valid"), to: output, most: 25_000_000)
        precondition(file.width == 320 && file.height == 180 && file.thumbnail == nil, "dimensions survive a thumbnail failure")
        let partial = work.appendingPathComponent("partial-thumbnail.mp4")
        _ = try await Maker.video(work.appendingPathComponent("valid"), to: partial, most: 25_000_000)
        precondition(!manager.fileExists(atPath: partial.appendingPathExtension("small").path), "a failed thumbnail write cannot leave a partial file")
        let separate = work.appendingPathComponent("another.mp4"), separateSmall = work.appendingPathComponent("another.mp4.small")
        try Data("existing thumbnail".utf8).write(to: separateSmall)
        _ = try await Maker.video(work.appendingPathComponent("valid"), to: separate, most: 25_000_000)
        let originalThumbnail = try Data(contentsOf: separateSmall)
        precondition(originalThumbnail == Data("existing thumbnail".utf8), "video preparation cannot overwrite an unowned thumbnail")
        let sentinel = try Data(contentsOf: output)
        do {
            _ = try await Maker.video(work.appendingPathComponent("valid"), to: output, most: 25_000_000)
            preconditionFailure("existing destination must be refused")
        } catch is Maker.Trouble {}
        let unchanged = try Data(contentsOf: output)
        precondition(unchanged == sentinel, "Maker must not delete an unowned output")
        let cancelled = Task { () -> Bool in
            let file = work.appendingPathComponent("cancel-preview.mp4")
            do { _ = try await Maker.video(work.appendingPathComponent("valid"), to: file, most: 25_000_000); return false }
            catch is CancellationError { return !manager.fileExists(atPath: file.path) }
            catch { return false }
        }
        let cleanlyCancelled = await cancelled.value
        precondition(cleanlyCancelled, "cancellation after export removes both output and thumbnail")
        print("Video Maker: precise errors, private diagnostics, dimensions without thumbnail, owned cleanup and post-export cancellation passed")
    }
}
