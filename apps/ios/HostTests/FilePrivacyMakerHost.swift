import Foundation

// These declarations exercise the exact production Maker.file method on a host without Apple SDKs.
// Conversions only record a call: their platform implementations have separate synthetic tests.
typealias CFURL = URL
func CGImageSourceCreateWithURL(_ url: CFURL, _ options: Int?) -> String? { url.path }

struct OutFile: Sendable {
    let path, name, mime: String
    var shape: [Int] = []
    var voice = false
}
struct UTType: Equatable, Sendable {
    let value: String
    static let gif = UTType(value: "gif"), image = UTType(value: "image"), movie = UTType(value: "movie"), audio = UTType(value: "audio")
    init(value: String) { self.value = value }
    init?(filenameExtension: String) {
        let ending = filenameExtension.lowercased()
        guard ["gif", "jpg", "jpeg", "png", "webp", "heic", "mp4", "mov", "m4a", "mp3", "wav", "flac", "opus", "pdf"].contains(ending) else { return nil }
        value = ending
    }
    func conforms(to type: UTType) -> Bool {
        if type == .image { return ["gif", "jpg", "jpeg", "png", "webp", "heic"].contains(value) }
        if type == .movie { return ["mp4", "mov"].contains(value) }
        if type == .audio { return ["m4a", "mp3", "wav", "flac", "opus"].contains(value) }
        return self == type
    }
    var preferredMIMEType: String? {
        ["gif": "image/gif", "jpg": "image/jpeg", "jpeg": "image/jpeg", "png": "image/png", "webp": "image/webp",
         "heic": "image/heic", "mp4": "video/mp4", "mov": "video/quicktime", "m4a": "audio/mp4",
         "mp3": "audio/mpeg", "wav": "audio/wav", "flac": "audio/flac", "opus": "audio/ogg", "pdf": "application/pdf"][value]
    }
}
enum FileType {
    static func ending(_ url: URL) -> String? {
        guard let data = try? Data(contentsOf: url), data.starts(with: [0xff, 0xd8, 0xff]) else { return nil }
        return "jpg"
    }
}
enum Words { static func size(_ count: Int) -> String { String(count) } }
enum Maker {
    struct Trouble: Error { let words: String }
    static let plainMost = 25_000_000, sealedMost = 100_000_000
    @MainActor static var conversions: [String] = []
    @MainActor static func photo(_ source: String?, to file: URL, hd: Bool) async throws -> OutFile {
        conversions.append(hd ? "hd" : "photo"); return OutFile(path: file.path, name: "Photo.jpg", mime: "image/jpeg")
    }
    @MainActor static func video(_ source: URL, to file: URL, most: Int) async throws -> OutFile {
        conversions.append("video"); return OutFile(path: file.path, name: "Video.mp4", mime: "video/mp4")
    }
    @MainActor static func gif(_ source: URL, to file: URL) async throws -> OutFile {
        conversions.append("gif"); return OutFile(path: file.path, name: "Animation.mp4", mime: "video/mp4")
    }
}

#if !SOUND_NOTE_APPLE_TESTS
/// Only the platform boundary is replaced. SoundNote policy and Maker.file run unchanged.
@MainActor enum SoundNoteExport {
    static var result: [Int]?
    static var cancel = false
    static func prepare(_ source: URL, to file: URL, most: Int) async throws -> [Int]? {
        Maker.conversions.append("audio")
        if cancel { throw CancellationError() }
        guard let result else { return nil }
        try Data("synthetic AAC boundary".utf8).write(to: file)
        return result
    }
}
#endif
