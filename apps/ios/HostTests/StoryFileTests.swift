import Foundation

@MainActor enum Choice {
    static var enabled = true
    static func on(_ key: String) -> Bool { enabled }
}

@MainActor final class Model {
    enum Failure: Error { case unavailable }
    var account: String? = "synthetic-self"
    var session: Int? = 17
    var online = true
    var paths: [String] = []
    var handler: ((String) async throws -> Void)?
    var storyEnvironment: StoryEnvironment { StoryEnvironment(enabled: Choice.enabled, online: online, account: account, session: session) }

    func ask(_ operation: String, _ fields: [String: Any?], slow: Bool) async throws -> [String: Any] {
        guard let path = fields["to"] as? String else { throw Failure.unavailable }
        paths.append(path)
        if let handler { try await handler(path) }
        else { try Data("Synthetic story bytes".utf8).write(to: URL(fileURLWithPath: path)) }
        return ["ok": true]
    }
}

@main struct StoryFileTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failed(description: "Line \(line): \(message)") }
    }
    private static var card: StoryCard { StoryCard("synthetic-self\tsynthetic-photo\t1800000000\t0\t1\tphoto\t\t\t\t")! }

    @MainActor static func main() async throws {
        try await cacheAndRetry()
        try await failedDownloads()
        try await closingAndSwitching()
        print("Stories files: \(checks) production-file regression checks passed")
    }

    @MainActor private static func cacheAndRetry() async throws {
        Choice.enabled = true
        let model = Model(), files = StoryFiles()
        defer { files.close() }
        let first = await files.media(card, model: model)
        let cached = await files.media(card, model: model)
        let still = await files.media(card, model: model, still: true)
        try expect(first != nil && first == cached && model.paths.count == 2, "successful media reads use the file cache and keep the still separately")
        files.discard(card)
        try expect(first.map { !FileManager.default.fileExists(atPath: $0.path) } == true && still.map { !FileManager.default.fileExists(atPath: $0.path) } == true, "a failed decode invalidates and removes the media and still files")
        let retried = await files.media(card, model: model)
        try expect(retried != nil && retried != first && model.paths.count == 3, "retry fetches fresh bytes instead of decoding the same corrupt cache forever")
        model.online = false
        let offline = await files.media(card, model: model)
        try expect(offline == retried && model.paths.count == 3, "already downloaded story media remains readable offline without a bridge call")
        Choice.enabled = false
        let disabled = await files.media(card, model: model)
        try expect(disabled == nil && model.paths.count == 3, "turning notes and stories off denies cached media too")
        Choice.enabled = true
    }

    @MainActor private static func failedDownloads() async throws {
        let model = Model(), files = StoryFiles()
        defer { files.close() }
        model.handler = { path in
            try Data("Incomplete".utf8).write(to: URL(fileURLWithPath: path))
            throw Model.Failure.unavailable
        }
        let failed = await files.media(card, model: model)
        try expect(failed == nil && model.paths.allSatisfy { !FileManager.default.fileExists(atPath: $0) }, "a transport error removes the partial download")
        model.handler = { path in try Data().write(to: URL(fileURLWithPath: path)) }
        let empty = await files.media(card, model: model)
        try expect(empty == nil && model.paths.allSatisfy { !FileManager.default.fileExists(atPath: $0) }, "an empty download is removed and remains retryable")
        model.handler = nil
        let retried = await files.media(card, model: model)
        try expect(retried != nil && model.paths.count == 3, "failed and empty files never enter the successful cache")
    }

    @MainActor private static func closingAndSwitching() async throws {
        let model = Model(), files = StoryFiles()
        var pending: CheckedContinuation<Void, Never>?
        model.handler = { path in
            try Data("Synthetic pending bytes".utf8).write(to: URL(fileURLWithPath: path))
            await withCheckedContinuation { pending = $0 }
        }
        let download = Task { @MainActor in await files.media(card, model: model) }
        for _ in 0..<1000 where pending == nil { await Task.yield() }
        try expect(pending != nil, "the real file request is suspended after its synthetic write")
        files.close()
        pending?.resume()
        let late = await download.value
        try expect(late == nil && model.paths.allSatisfy { !FileManager.default.fileExists(atPath: $0) }, "closing during a download cannot resurrect the old file cache")
        let other = StoryFiles()
        defer { other.close() }
        model.handler = nil
        let loaded = await other.media(card, model: model)
        try expect(loaded != nil, "a new file holder may read in the current account scope")
        let count = model.paths.count
        model.session = 18
        let changed = await other.media(card, model: model)
        try expect(changed == nil && model.paths.count == count, "a reconnected session cannot use a previous session’s story identifiers or bytes")
    }
}
