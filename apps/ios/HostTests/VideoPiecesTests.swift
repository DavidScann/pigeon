import Foundation

@main @MainActor enum VideoPiecesTests {
    static func main() async throws {
        let size = 131_072, total = 11 * size + 23
        var calls: [Int] = []
        func piece(_ index: Int) -> [String: Any] {
            ["size": size, "total": index == 0 ? total : 0,
             "bytes": Data(repeating: UInt8(index), count: size).base64EncodedString()]
        }
        let cache = try await VideoPieces { index in calls.append(index); await Task.yield(); return piece(index) }
        let first = try await cache.read(at: size - 1, count: Int.max)
        precondition(first == Data([0]) && calls == [0])
        let a = Task { try await cache.read(at: size, count: 4) }
        let b = Task { try await cache.read(at: size + 8, count: 4) }
        let both = try await [a.value, b.value]
        precondition(both == [Data(repeating: 1, count: 4), Data(repeating: 1, count: 4)] && calls == [0, 1])
        let tail = try await cache.read(at: total - 8, count: 120)
        precondition(tail == Data(repeating: 11, count: 8))
        let eof = try await cache.read(at: total, count: 10)
        precondition(eof.isEmpty)
        for index in 2...10 {
            let bytes = try await cache.read(at: index * size, count: 1)
            precondition(bytes == Data([UInt8(index)]))
        }
        _ = try await cache.read(at: 0, count: 1)
        precondition(calls.last == 0 && calls.count == 13)
        for offset in [-1, total + 1, Int.max] {
            do { _ = try await cache.read(at: offset, count: 1); fatalError("invalid offset") } catch VideoPieces.Failure.invalid {}
        }
        cache.close()
        do { _ = try await cache.read(at: 0, count: 1); fatalError("closed") } catch VideoPieces.Failure.invalid {}
        for key in ["total", "size", "bytes"] {
            do {
                _ = try await VideoPieces { index in var row = piece(index); row[key] = 0; return row }
                fatalError("accepted invalid " + key)
            } catch VideoPieces.Failure.invalid {}
        }
        let bad = try await VideoPieces { index in
            var row = piece(index)
            if index > 0 { row["total"] = total - 1 }
            return row
        }
        do { _ = try await bad.read(at: size, count: 1); fatalError("length changed") } catch VideoPieces.Failure.invalid {}
        print("Video pieces passed bounds, concurrent reads, seek, eviction, padding, malformed replies and closure")
    }
}
