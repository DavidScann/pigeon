import Foundation

struct OutFile {
    var path: String, name: String, mime: String
    var width: Int, height: Int
    var thumbnail: String?
}

enum Maker {
    struct Trouble: Error { let words: String }
    // Deliberately fail thumbnail extraction: attachment dimensions must come from the video,
    // and cancellation after successful preparation must still remove the video.
    static func frame(_ file: URL) async -> Int? {
        if file.lastPathComponent == "cancel-preview.mp4" { withUnsafeCurrentTask { $0?.cancel() } }
        if file.lastPathComponent == "partial-thumbnail.mp4" { return 1 }
        return nil
    }
    static func thumbnail(_ image: Int, beside file: URL) -> String? {
        try? Data("partial thumbnail".utf8).write(to: file.appendingPathExtension("small"))
        return nil
    }
}

#if !canImport(AVFoundation)
// The exact production Maker.video body is compiled on Linux. Only the Apple adapter is stubbed.
enum VideoPreparationExport {
    static func prepare(_ source: URL, to file: URL, most: Int) async throws {
        if FileManager.default.fileExists(atPath: file.path) { throw VideoPreparation.Failure.destination }
        switch source.lastPathComponent {
        case "unreadable": throw VideoPreparation.Failure.unreadable
        case "protected": throw VideoPreparation.Failure.protected
        case "sourceTooLarge": throw VideoPreparation.Failure.sourceTooLarge
        case "sourceTooLong": throw VideoPreparation.Failure.sourceTooLong
        case "unsupported": throw VideoPreparation.Failure.unsupported
        case "tooLarge": throw VideoPreparation.Failure.tooLarge
        case "invalidOutput": throw VideoPreparation.Failure.invalidOutput
        case "storage": throw VideoPreparation.Failure.storage
        case "unknown": throw NSError(domain: "Synthetic", code: 1, userInfo: [NSLocalizedDescriptionKey: "PRIVATE-picked-filename"])
        default: break
        }
        try Data("prepared".utf8).write(to: file)
    }
    static func facts(_ file: URL) async throws -> VideoPreparation.Facts {
        VideoPreparation.Facts(bytes: 8, seconds: 1, videos: [.init(codec: .h264, width: 320, height: 180, fps: 30, seconds: 1, ordinary: true)])
    }
}
#endif
