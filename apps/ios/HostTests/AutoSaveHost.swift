import Foundation

// In-memory stand-ins for unavailable Apple frameworks. No account, network, Photos library or disk image is used.
final class AutoSaveDefaults {
    static let shared = AutoSaveDefaults()
    var values: [String: Any] = [:]
    func object(forKey key: String) -> Any? { values[key] }
    func set(_ value: Any?, forKey key: String) { values[key] = value }
}

typealias Row = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func flag(_ key: String) -> Bool { self[key] as? Bool ?? false }
}
struct Message {
    let id: String, thread: String
    init(_ row: Row, me: String) { id = row.text("id"); thread = row.text("thread") }
}
@MainActor final class Keep {
    var saved = Saved()
    var writes: [Data] = []
    func change(_ edit: (inout Saved) -> Void) { edit(&saved) }
    func write() { writes.append(try! JSONEncoder().encode(saved)) }
}

@MainActor final class UIApplication {
    enum State { case active, inactive, background }
    static let shared = UIApplication()
    var applicationState = State.active, isProtectedDataAvailable = true
}

@MainActor final class Model {
    var account: String? = "100", accountGeneration = 0, accountBusy = false, hidden = false, demo = false, sparing = false
    var keep = Keep()
    var media = Media()
    var eligible = true, readFails = false
    var queries: [(thread: String, fields: [String: Any?])] = []
    var beforeAsk: ((Int) async -> Void)?
    init() { media.model = self }
    func isCurrentAccount(_ generation: Int) -> Bool { account != nil && generation == accountGeneration && !accountBusy }
    func ask(_ what: String, _ fields: [String: Any?] = [:], in thread: String = "") async throws -> Row {
        precondition(what == "photo_savable", "automatic saving must use the database eligibility check")
        queries.append((thread, fields))
        await beforeAsk?(queries.count)
        if readFails { throw AutoSaveHostError.failed }
        return ["savable": eligible]
    }
}

@MainActor final class Media {
    weak var model: Model?
    var loads = 0, beforeLoad: (() async -> Void)?
    var automaticLoads: [Bool] = []
    var loaded: URL? = URL(fileURLWithPath: "/synthetic/received-photo.jpg")
    func file(_ message: Message, quiet: Bool = false, automatic: Bool = false) async -> URL? {
        if automatic && model?.sparing == true { return nil }
        loads += 1
        automaticLoads.append(automatic)
        await beforeLoad?()
        return automatic && model?.sparing == true ? nil : loaded
    }
}

enum AutoSaveHostError: Error { case failed }
enum PHAuthorizationStatus { case authorized, limited, denied, restricted, notDetermined }
enum PHAccessLevel { case addOnly }
enum PHAssetResourceType { case photo, video }

final class AutoSaveLibrary: @unchecked Sendable {
    static let shared = AutoSaveLibrary()
    private let lock = NSLock()
    private var files: [URL] = []
    var saved: [URL] { lock.lock(); defer { lock.unlock() }; return files }
    func save(_ file: URL) { lock.lock(); defer { lock.unlock() }; files.append(file) }
    func reset() { lock.lock(); defer { lock.unlock() }; files = [] }
}

@MainActor final class PHPhotoLibrary {
    static let library = PHPhotoLibrary()
    static var status = PHAuthorizationStatus.authorized
    static var authorizations = 0, changes = 0, fail = false
    static var beforeAuthorization: (() async -> Void)?, beforeChanges: (() async -> Void)?, afterChanges: (() async -> Void)?
    static func shared() -> PHPhotoLibrary { library }
    static func requestAuthorization(for level: PHAccessLevel) async -> PHAuthorizationStatus {
        authorizations += 1
        await beforeAuthorization?()
        return status
    }
    func performChanges(_ change: @escaping @Sendable () -> Void) async throws {
        Self.changes += 1
        await Self.beforeChanges?()
        if Self.fail { throw AutoSaveHostError.failed }
        // Like PhotoKit, execute the change block off the main queue. Production rechecks main before writing.
        await Task.detached { change() }.value
        await Self.afterChanges?()
    }
}
final class PHAssetCreationRequest {
    static func forAsset() -> PHAssetCreationRequest { PHAssetCreationRequest() }
    func addResource(with type: PHAssetResourceType, fileURL: URL, options: Any?) { AutoSaveLibrary.shared.save(fileURL) }
}
@MainActor enum FileType {
    static var type = "image/jpeg"
    static var detected: String? = "jpg"
    static func mime(_ file: URL) -> String { type }
    static func ending(_ file: URL) -> String? { detected }
}
@MainActor enum Toast {
    static var messages: [String] = []
    static func say(_ words: String) { messages.append(words) }
}
