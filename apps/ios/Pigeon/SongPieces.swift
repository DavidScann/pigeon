import Foundation

/// Android's audio pieces are 32 KiB and bounded to 8 MiB by Rust. Nothing is written to disk.
@MainActor final class SongPieces {
    typealias Fetch = (Int) async throws -> [String: Any]
    enum Failure: Error { case invalid }
    static let size = 32_768, maximum = 8_388_608
    let total: Int
    private let fetch: Fetch
    private let current: () -> Bool
    private var cache: [Int: Data] = [:]
    private var order: [Int] = []
    private var pending: [Int: Task<Data, Error>] = [:]
    private var closed = false

    init(current: @escaping () -> Bool, fetch: @escaping Fetch) async throws {
        guard current(), !Task.isCancelled else { throw CancellationError() }
        let first = try await fetch(0)
        guard current(), !Task.isCancelled else { throw CancellationError() }
        guard let total = SongWire.integer(first["total"]), (1...Self.maximum).contains(total) else { throw Failure.invalid }
        self.total = total; self.current = current; self.fetch = fetch
        cache[0] = try Self.decode(first, total: total, index: 0)
        order = [0]
    }

    private static func decode(_ row: [String: Any], total: Int, index: Int) throws -> Data {
        let offset = index * size
        guard offset >= 0, offset < total, SongWire.integer(row["total"]) == total, SongWire.integer(row["size"]) == size,
              let encoded = row["bytes"] as? String, encoded.utf8.count <= (size + 2) / 3 * 4,
              let bytes = Data(base64Encoded: encoded), bytes.count == min(size, total - offset) else { throw Failure.invalid }
        return bytes
    }

    func read(at offset: Int, count: Int) async throws -> Data {
        guard !closed, current(), !Task.isCancelled else { throw CancellationError() }
        guard offset >= 0, offset <= total, count >= 0 else { throw Failure.invalid }
        guard offset < total && count > 0 else { return Data() }
        let index = offset / Self.size, start = offset % Self.size
        let data: Data
        if let hit = cache[index] { data = hit }
        else if let task = pending[index] { data = try await task.value }
        else {
            guard pending.count < 4 else { throw Failure.invalid }
            let task = Task { [fetch, current, total] in
                guard current(), !Task.isCancelled else { throw CancellationError() }
                let row = try await fetch(index)
                guard current(), !Task.isCancelled else { throw CancellationError() }
                return try Self.decode(row, total: total, index: index)
            }
            pending[index] = task
            defer { pending[index] = nil }
            data = try await task.value
            guard !closed, current(), !Task.isCancelled else { throw CancellationError() }
            if order.count == 8 { cache[order.removeFirst()] = nil }
            cache[index] = data; order.append(index)
        }
        guard !closed, current(), !Task.isCancelled else { throw CancellationError() }
        return data.subdata(in: start..<(start + min(count, data.count - start)))
    }

    func close() {
        closed = true
        for task in pending.values { task.cancel() }
        pending.removeAll(); cache.removeAll(); order.removeAll()
    }
}
