import Foundation

/// Encrypted sticker picks are new, unforwarded WebP files. A recent keeps its original bytes;
/// a catalog pick prefers its moving WebP, then its still, with conversion only for that still.
enum StickerSend {
    enum Source: Equatable {
        case recent(thread: String, message: String)
        case catalog(Int)
    }
    struct Trouble: Error { let words: String }
    struct Picture: Equatable, Sendable {
        let width, height: Int
        var valid: Bool { (1...32_768).contains(width) && (1...32_768).contains(height) }
    }
    struct Driver {
        var current: () -> Bool
        var route: () async throws -> Int
        var place: (String) -> URL?
        var fetch: (Source, Bool, URL) async throws -> Void
        var picture: (URL) async -> Picture?
        var convert: (URL, URL) async throws -> Void
    }
    struct Prepared {
        let file: OutFile
        let current: () -> Bool
        let paths: [URL]

        /// Once accepted the outbox owns the WebP. Every other scratch file can go immediately.
        func discard(keepingFile: Bool = false) {
            for path in paths where !keepingFile || path.path != file.path { try? FileManager.default.removeItem(at: path) }
        }
    }
    // Stickers use the encrypted small-file route, not the 100 MB large-file route.
    static let mostBytes = 8 * 1024 * 1024

    static func isWebP(_ url: URL) -> Bool {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return false }
        defer { try? handle.close() }
        guard let bytes = try? handle.read(upToCount: 16), bytes.count > 12 else { return false }
        return bytes.prefix(4) == Data("RIFF".utf8) && bytes.dropFirst(8).prefix(4) == Data("WEBP".utf8)
    }

    private static func fits(_ url: URL) -> Bool {
        guard let size = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size]) as? NSNumber else { return false }
        return size.int64Value > 0 && size.int64Value <= Int64(mostBytes)
    }

    @MainActor static func prepare(_ source: Source, using driver: Driver) async throws -> Prepared {
        var paths: [URL] = []
        var retained = false
        defer { if !retained { for path in paths { try? FileManager.default.removeItem(at: path) } } }
        func check() throws {
            guard !Task.isCancelled, driver.current() else { throw CancellationError() }
        }
        func route() async throws {
            try check()
            let kind = try await driver.route()
            try check()
            guard kind == 2 else { throw Trouble(words: "This chat changed or can’t receive stickers. Open it again.") }
        }
        func room(_ ending: String) throws -> URL {
            try check()
            guard let url = driver.place(ending) else { throw Trouble(words: "Couldn’t prepare this sticker.") }
            paths.append(url)
            return url
        }
        func picture(_ url: URL) async throws -> Picture? {
            try check()
            guard fits(url), isWebP(url) else { return nil }
            let found = await driver.picture(url)
            try check()
            return found.flatMap { $0.valid ? $0 : nil }
        }
        func fetch(_ moving: Bool) async throws -> URL {
            let to = try room("tmp")
            try await driver.fetch(source, moving, to)
            try check()
            return to
        }

        try await route()
        let selected: URL
        let dimensions: Picture
        switch source {
        case .recent(let thread, let message):
            guard !thread.isEmpty, !message.isEmpty else { throw Trouble(words: "That sticker is not available.") }
            let original = try await fetch(false)
            guard let found = try await picture(original) else { throw Trouble(words: "That sticker is not available as WebP.") }
            (selected, dimensions) = (original, found)
        case .catalog(let id):
            guard id > 0 else { throw Trouble(words: "That sticker is not available.") }
            var moving: (URL, Picture)?
            do {
                let original = try await fetch(true)
                if let found = try await picture(original) { moving = (original, found) }
            } catch { try check() }
            if let moving {
                (selected, dimensions) = moving
            } else {
                let still = try await fetch(false)
                guard fits(still) else { throw Trouble(words: "This sticker is empty or too large.") }
                if isWebP(still) {
                    guard let found = try await picture(still) else { throw Trouble(words: "That sticker is not available.") }
                    (selected, dimensions) = (still, found)
                } else {
                    let converted = try room("webp")
                    try await driver.convert(still, converted)
                    try check()
                    guard let found = try await picture(converted) else { throw Trouble(words: "This sticker can’t be converted to WebP.") }
                    (selected, dimensions) = (converted, found)
                }
            }
        }
        try await route()
        // Give viewers the right extension without transcoding an original, including animated WebP.
        let destination = try room("webp")
        try FileManager.default.moveItem(at: selected, to: destination)
        let file = OutFile(path: destination.path, name: "Sticker.webp", mime: "image/webp",
                           width: dimensions.width, height: dimensions.height, sticker: true)
        retained = true
        return Prepared(file: file, current: driver.current, paths: paths)
    }
}
