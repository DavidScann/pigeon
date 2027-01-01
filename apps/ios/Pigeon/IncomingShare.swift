import Foundation

/// A review owns its temporary copies. They never become outbox items until a recipient is chosen.
final class IncomingShare: Identifiable, Sendable {
    enum Failure: LocalizedError {
        case text, count, caption, file, size, unavailable, busy

        var errorDescription: String? {
            switch self {
            case .text: return "Choose some text or a link up to 20,000 UTF-8 bytes."
            case .count: return "Choose between 1 and 30 files."
            case .caption: return "A caption requires one photo or video and can contain up to 20,000 UTF-8 bytes."
            case .file: return "Pigeon couldn’t open one of the files. Check the selection and try again."
            case .size: return "Choose nonempty files up to 100 MB each."
            case .unavailable: return "Open Pigeon, unlock it and sign in before sharing."
            case .busy: return "Finish the open screen in Pigeon before sharing again."
            }
        }
    }

    enum Source: Sendable {
        case document(URL)
        case shortcut(URL, String)
        case bytes(Data, String)
    }

    let id = UUID()
    let generation: Int
    let text: String?
    let caption: String
    let files: [URL]
    private let directory: URL?
    private static let limit = 100_000_000

    // Clean up an interrupted import on the next launch. Never sweep another live review.
    private static let root: URL = {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-incoming", isDirectory: true)
        try? FileManager.default.removeItem(at: folder)
        return folder
    }()

    static func prepare() { _ = root }

    static func cleanText(_ raw: String) -> String? {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !text.utf8.contains(0), text.utf8.count <= 20_000 else { return nil }
        return text
    }

    init(text raw: String, generation: Int) throws {
        guard let words = Self.cleanText(raw) else { throw Failure.text }
        self.generation = generation
        text = words
        caption = ""
        files = []
        directory = nil
    }

    /// Read one input at a time. If any input fails, discard the entire selection.
    init(count: Int, generation: Int, caption raw: String? = nil, source: (Int) throws -> Source) throws {
        guard (1...30).contains(count) else { throw Failure.count }
        let words = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard words.isEmpty || count == 1 && Self.cleanText(words) != nil else { throw Failure.caption }
        caption = words
        let folder = Self.root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        var staged: [URL] = []
        do {
            for index in 0..<count {
                try Task.checkCancellation()
                let input = try source(index)
                let name: String
                switch input {
                case .document(let url): name = url.lastPathComponent
                case .shortcut(_, let filename), .bytes(_, let filename): name = filename
                }
                guard !name.isEmpty, name != ".", name != "..", name.utf8.count <= 255,
                      name.rangeOfCharacter(from: .controlCharacters.union(CharacterSet(charactersIn: "/\\:"))) == nil,
                      !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { throw Failure.file }
                let parent = folder.appendingPathComponent(String(index), isDirectory: true)
                let to = parent.appendingPathComponent(name, isDirectory: false)
                let manager = FileManager.default
                var attributes: [FileAttributeKey: Any] = [.posixPermissions: 0o700]
                #if os(iOS)
                attributes[.protectionKey] = FileProtectionType.complete
                #endif
                try manager.createDirectory(at: parent, withIntermediateDirectories: true, attributes: attributes)
                switch input {
                case .bytes(let data, _):
                    guard (1...Self.limit).contains(data.count) else { throw Failure.size }
                    try data.write(to: to, options: .withoutOverwriting)
                case .document(let url): try Self.copy(url, to: to, document: true)
                case .shortcut(let url, _): try Self.copy(url, to: to, document: false)
                }
                #if os(iOS)
                try manager.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: to.path)
                #endif
                staged.append(to)
            }
            try Task.checkCancellation()
        } catch {
            try? FileManager.default.removeItem(at: folder)
            if error is CancellationError { throw error }
            throw error as? Failure ?? .file
        }
        self.generation = generation
        directory = folder
        files = staged
        text = nil
    }

    deinit { if let directory { try? FileManager.default.removeItem(at: directory) } }

    private static func copy(_ url: URL, to destination: URL, document: Bool) throws {
        guard url.isFileURL, (url.host ?? "").isEmpty || url.host == "localhost" else { throw Failure.file }
        #if os(iOS)
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let path = url.resolvingSymlinksInPath().standardizedFileURL.path
        let home = URL(fileURLWithPath: NSHomeDirectory()).resolvingSymlinksInPath().path + "/"
        // Open In copies documents into Inbox. A URL may never select a saved account file.
        let inbox = home + "Documents/Inbox/"
        let temporary = FileManager.default.temporaryDirectory.resolvingSymlinksInPath().path + "/"
        if path.hasPrefix(home) {
            let imported = path.hasPrefix(temporary) && url.deletingLastPathComponent().lastPathComponent.hasSuffix("-Inbox")
            guard path.hasPrefix(inbox) || imported || (!document && path.hasPrefix(temporary)) else { throw Failure.file }
        } else if document && !scoped { throw Failure.file }
        #endif
        let files = FileManager.default
        let attributes = try files.attributesOfItem(atPath: url.path)
        guard attributes[.type] as? FileAttributeType == .typeRegular,
              let size = (attributes[.size] as? NSNumber)?.intValue else { throw Failure.file }
        guard (1...limit).contains(size) else { throw Failure.size }
        let reader = try FileHandle(forReadingFrom: url)
        defer { try? reader.close() }
        guard files.createFile(atPath: destination.path, contents: nil) else { throw Failure.file }
        let writer = try FileHandle(forWritingTo: destination)
        defer { try? writer.close() }
        var read = 0
        while let data = try reader.read(upToCount: 512 * 1024), !data.isEmpty {
            try Task.checkCancellation()
            read += data.count
            guard read <= size else { throw Failure.file }
            try writer.write(contentsOf: data)
        }
        guard read == size else { throw Failure.file }
        try writer.close()
    }
}
