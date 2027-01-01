import Foundation

/// Lossless, bounded container edits for files sent without conversion. A nil result means keep the
/// entire original and its warning. Never decode, recompress, truncate a trailer, or guess a format.
enum FilePrivacy {
    static let warning = "The original file may include location or other metadata."
    static let disclosure = "Pigeon removes location and camera metadata from supported files only when it can keep their quality, orientation and animation. Otherwise the original file is sent. File names, visible content and color profiles may still identify you."
    // Avoid holding an encrypted chat's entire 100 MB attachment and a second output in memory.
    static let inspectionLimit = 32_000_000
    static let partLimit = 10_000

    /// Edits only the private outbox copy. A failed inspection or write retains that copy unchanged.
    /// The caller still enforces the chat's actual byte limit before and after this operation.
    static func clean(_ file: URL, most: Int) async throws -> Bool {
        let work = Task.detached(priority: .userInitiated) { () throws -> Bool in
            try Task.checkCancellation()
            guard let size = (try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.intValue,
                  size > 0, size <= min(most, inspectionLimit),
                  let handle = try? FileHandle(forReadingFrom: file) else { return false }
            defer { try? handle.close() }
            guard let head = try? handle.read(upToCount: 16), supported(Bytes(head)),
                  let original = try? Data(contentsOf: file, options: .mappedIfSafe), original.count == size else { return false }
            let result = cleaned(original)
            try Task.checkCancellation()
            guard let result else { return false }
            if result == original { return true }
            // Atomic replacement never exposes a partially cleaned file to a later send.
            do { try result.write(to: file, options: .atomic); return true }
            catch { return false }
        }
        return try await withTaskCancellationHandler(operation: { try await work.value }, onCancel: { work.cancel() })
    }

    static func cleaned(_ original: Data) -> Data? {
        guard original.count <= inspectionLimit, !Task.isCancelled else { return nil }
        let bytes = Bytes(original)
        let made: Data?
        if bytes.has([0xff, 0xd8, 0xff], at: 0) { made = jpeg(bytes) }
        else if bytes.has([137, 80, 78, 71, 13, 10, 26, 10], at: 0) { made = png(bytes) }
        else if bytes.has("RIFF", at: 0) && bytes.has("WEBP", at: 8) { made = webp(bytes) }
        else { return nil }
        guard let made, made.count > 0, made.count <= original.count else { return nil }
        return made
    }

    private static func supported(_ bytes: Bytes) -> Bool {
        bytes.has([0xff, 0xd8, 0xff], at: 0) || bytes.has([137, 80, 78, 71, 13, 10, 26, 10], at: 0)
            || bytes.has("RIFF", at: 0) && bytes.has("WEBP", at: 8)
    }

    struct Bytes {
        let data: Data
        init(_ data: Data) { self.data = data }
        var count: Int { data.count }
        subscript(_ at: Int) -> UInt8 { data[data.startIndex + at] }
        func has(_ values: [UInt8], at: Int) -> Bool {
            at >= 0 && at <= count && values.count <= count - at && values.indices.allSatisfy { self[at + $0] == values[$0] }
        }
        func has(_ text: String, at: Int) -> Bool { has(Array(text.utf8), at: at) }
        func number(_ at: Int, _ length: Int, little: Bool = false) -> Int {
            var value = 0
            for index in 0..<length { value = (value << 8) | Int(self[at + (little ? length - index - 1 : index)]) }
            return value
        }
        func slice(_ range: Range<Int>) -> Data { Data(data[(data.startIndex + range.lowerBound)..<(data.startIndex + range.upperBound)]) }
        func name(_ at: Int) -> String { String(decoding: slice(at..<at + 4), as: UTF8.self) }
    }

    /// Keep ranges until the entire container is understood. Failed parsing cannot partially edit it.
    struct Pieces {
        var parts: [Data] = []
        mutating func keep(_ bytes: Bytes, _ range: Range<Int>) { parts.append(bytes.slice(range)) }
        mutating func add(_ data: Data) { parts.append(data) }
        func joined() -> Data { parts.reduce(into: Data()) { $0.append($1) } }
    }

    static func integer(_ value: Int, bytes: Int = 4, little: Bool = false) -> Data {
        Data((0..<bytes).map { UInt8(truncatingIfNeeded: value >> (8 * (little ? $0 : bytes - $0 - 1))) })
    }
}
