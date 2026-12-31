import Foundation

/// A small per-player cache. Rust sets the total on the first piece and may return zero on later ones.
@MainActor final class VideoPieces {
    typealias Fetch = (Int) async throws -> [String: Any]
    enum Failure: Error { case invalid }
    let total, size: Int
    private let fetch: Fetch
    private var cache: [Int: Data] = [:]
    private var order: [Int] = []
    private var pending: [Int: Task<Data, Error>] = [:]
    private var closed = false

    init(fetch: @escaping Fetch) async throws {
        let first = try await fetch(0)
        try Task.checkCancellation()
        guard let total = first["total"] as? Int, (1...104_857_600).contains(total),
              let size = first["size"] as? Int, size == 131_072 else { throw Failure.invalid }
        self.total = total; self.size = size; self.fetch = fetch
        cache[0] = try Self.decode(first, total: total, size: size, at: 0)
        order = [0]
    }

    private static func decode(_ row: [String: Any], total: Int, size: Int, at offset: Int) throws -> Data {
        guard let length = row["total"] as? Int, length == total || (offset > 0 && length == 0),
              row["size"] as? Int == size, let text = row["bytes"] as? String,
              let bytes = Data(base64Encoded: text), bytes.count <= size,
              bytes.count >= min(size, total - offset) else { throw Failure.invalid }
        // Never expose final-piece padding to the decoder.
        return bytes.prefix(total - offset)
    }

    func close() {
        closed = true
        for task in pending.values { task.cancel() }
        pending.removeAll(); cache.removeAll(); order.removeAll()
    }

    /// Return at most one piece at a time, even if the player asks for the rest of the file.
    func read(at offset: Int, count: Int) async throws -> Data {
        try Task.checkCancellation()
        guard !closed, offset >= 0, offset <= total, count >= 0 else { throw Failure.invalid }
        guard offset < total && count > 0 else { return Data() }
        let index = offset / size, start = offset % size
        let data: Data
        if let hit = cache[index] { data = hit }
        else if let work = pending[index] { data = try await work.value }
        else {
            guard pending.count < 6 else { throw Failure.invalid }
            let work = Task { [fetch, total, size] in
                let row = try await fetch(index)
                try Task.checkCancellation()
                return try Self.decode(row, total: total, size: size, at: index * size)
            }
            pending[index] = work
            defer { pending[index] = nil }
            data = try await work.value
            guard !closed else { throw CancellationError() }
            if order.count == 8 { cache[order.removeFirst()] = nil }
            cache[index] = data
            order.append(index)
        }
        try Task.checkCancellation()
        guard !closed else { throw CancellationError() }
        return data.subdata(in: start..<(start + min(count, data.count - start)))
    }
}
