import Foundation

/// Android MediaSends' selection rules, applied to the files that actually finished preparation.
enum PhotoBatch {
    struct Selection {
        var files: [OutFile]
        var text: String
        var problem: String?

        /// The selection still owns these copies until the outbox has taken every item.
        func discard() {
            for path in Set(files.flatMap { [$0.path, $0.thumbnail].compactMap { $0 } }) {
                try? FileManager.default.removeItem(atPath: path)
            }
        }
    }

    private static func pictured(_ file: OutFile) -> Bool {
        !file.voice && !file.sticker && ["image/jpeg", "image/png", "image/webp", "image/gif", "video/mp4"].contains(file.mime)
    }

    static func plan(_ prepared: [OutFile], caption: String, encrypted: Bool, replying: Bool,
                     asFiles: Bool = false, once: Bool = false) -> Selection {
        var files = prepared
        var words = caption.trimmingCharacters(in: .whitespacesAndNewlines)
        let worded = !words.isEmpty || replying
        for index in files.indices {
            files[index].batch = nil
            if once && encrypted && files.count == 1 && !asFiles && pictured(files[index])
                && !files[index].gif && files[index].mime != "image/gif" { files[index].once = true }
            if !words.isEmpty && !asFiles && pictured(files[index]) && !files[index].once {
                files[index].caption = words
                words = ""
            }
        }
        // A plain set is one captioned/replied message. In encrypted chats its first worded item stands alone.
        var together = asFiles ? [] : files.indices.filter { pictured(files[$0]) && !files[$0].once }
        if encrypted && worded && !together.isEmpty { together.removeFirst() }
        // PhotoSet::new accepts at most 1,000 members; never put an invalid count on the bridge.
        for start in stride(from: 0, to: together.count, by: 1_000) {
            let group = Array(together[start..<min(start + 1_000, together.count)])
            guard group.count > 1 else { continue }
            let id = UUID().uuidString
            for (index, position) in group.enumerated() {
                files[position].batch = .init(id: id, size: group.count, index: index, joined: !encrypted)
            }
        }
        return Selection(files: files, text: words)
    }

    /// Preparation owns all staged paths, including files a failed conversion left behind. Nothing is queued
    /// until this returns. Cancellation discards the whole selection, never a prefix of a joined message.
    @MainActor static func prepare(_ sources: [URL], caption: String, encrypted: Bool, replying: Bool,
                                  asFiles: Bool, once: Bool, place: @escaping (String) -> URL?,
                                  make: (URL, (String) -> URL?) async throws -> OutFile,
                                  failure: (Error) -> String) async throws -> Selection {
        var reserved: [URL] = [], files: [OutFile] = []
        var problem: String?
        var transferred = false
        defer {
            let kept = transferred ? Set(files.flatMap { [$0.path, $0.thumbnail].compactMap { $0 } }) : []
            for url in reserved.flatMap({ [$0, $0.appendingPathExtension("small")] }) where !kept.contains(url.path) {
                try? FileManager.default.removeItem(at: url)
            }
            if !transferred { Selection(files: files, text: "").discard() }
        }
        for source in sources {
            try Task.checkCancellation()
            do {
                let file = try await make(source) { ending in
                    let url = place(ending)
                    if let url { reserved.append(url) }
                    return url
                }
                files.append(file)
                try Task.checkCancellation()
            } catch {
                if error is CancellationError || Task.isCancelled { throw CancellationError() }
                problem = failure(error)
            }
        }
        try Task.checkCancellation()
        var selection = plan(files, caption: caption, encrypted: encrypted, replying: replying,
                             asFiles: asFiles, once: once && sources.count == 1)
        selection.problem = problem
        // Preserve the old fallback: a failed attachment must not unexpectedly send its caption by itself.
        if problem != nil { selection.text = "" }
        transferred = true
        return selection
    }
}
