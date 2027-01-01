import Foundation

@main enum StickerPixelsImageIOTests {
    static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let output = root.appendingPathComponent("swift-imageio.webp")
        let source = root.appendingPathComponent("synthetic")
        try await StickerSendImageIO.convert(source, output)
        let encoded = try Data(contentsOf: output)
        precondition(encoded.count > 20 && encoded.dropFirst(8).prefix(8) == Data("WEBPVP8L".utf8))
        let picture = await StickerSendImageIO.picture(source)
        precondition(picture?.width == 2 && picture?.height == 2)
        for bad in ["missing", "oversized", "zero"] {
            let destination = root.appendingPathComponent(bad + ".webp")
            do {
                try await StickerSendImageIO.convert(root.appendingPathComponent(bad), destination)
                preconditionFailure("invalid decoded image must fail")
            } catch is StickerSend.Trouble { }
            precondition(!FileManager.default.fileExists(atPath: destination.path))
        }
        let unwritable = root.appendingPathComponent("absent/sticker.webp")
        do {
            try await StickerSendImageIO.convert(source, unwritable)
            preconditionFailure("file write failure must propagate")
        } catch { }
        precondition(!FileManager.default.fileExists(atPath: unwritable.path))

        let cancelled = root.appendingPathComponent("cancelled.webp")
        let blocked = root.appendingPathComponent("blocked")
        let work = Task.detached { try await StickerSendImageIO.convert(blocked, cancelled) }
        precondition(StickerPixelDrawGate.shared.arrived.wait(timeout: .now() + 10) == .success)
        work.cancel()
        StickerPixelDrawGate.shared.release.signal()
        do {
            try await work.value
            preconditionFailure("cancelled conversion must throw")
        } catch is CancellationError { }
        precondition(!FileManager.default.fileExists(atPath: cancelled.path), "the worker must finish before cleanup")
        print("Sticker ImageIO contract host: production conversion, oriented decode options, RGBA layout, cancellation and file failure cleanup passed")
    }
}
