import Foundation

protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> { var wrappedValue: Value }
final class UIImage {
    var size = CGSize(width: 2, height: 2)
    var scale: CGFloat = 1
    var images: [UIImage]?
}
enum Pictures {
    static func load(_ url: URL, edge: Int) async -> UIImage? { FileManager.default.fileExists(atPath: url.path) ? UIImage() : nil }
    static func moving(_ url: URL, edge: Int) async -> UIImage? { nil }
}
enum Toast { static func say(_ text: String) {} }
enum FileType { static func name(_ name: String, of kind: Kind, at file: URL) -> String { "asset.jpg" } }
extension URLResourceKey { static var volumeAvailableCapacityForImportantUsageKey: Self { .volumeAvailableCapacityKey } }
extension URLResourceValues { var volumeAvailableCapacityForImportantUsage: Int64? { 100_000_000 } }

@MainActor final class Model {
    var sparing = true
    var session: Int? = 1
    var online = true
    var accountGeneration = 0
    func isCurrentAccount(_ generation: Int) -> Bool { generation == accountGeneration }
    let media = Media()
    var local: [Bool] = []
    var fetches = 0, portraits = 0, ended = 0
    var before: ((String) -> Void)?
    var progressObserved: (() -> Bool)?
    init() { media.model = self }
    func ask(_ op: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        before?(op)
        switch op {
        case "parts": return ["encrypted": true]
        case "preview":
            let restricted = fields["local_only"] as! Bool
            local.append(restricted)
            if restricted && fields["message"] as? String != "embedded" { throw Engine.Refused(code: "none") }
        case "begin_transfer": return ["transfer": 1]
        case "end_transfer": ended += 1; return [:]
        case "fetch":
            fetches += 1
            if let progressObserved {
                for _ in 0..<200 where !progressObserved() { try await Task.sleep(nanoseconds: 10_000_000) }
                precondition(progressObserved(), "the transfer must publish progress while running")
            }
        case "picture_versions": return ["versions": ["c:1": "1"]]
        case "picture": portraits += 1
        case "transfer_progress": return ["total": 2_000_000, "done": 1_000_000]
        default: fatalError("Unexpected operation \(op)")
        }
        try Data([1, 2, 3]).write(to: URL(fileURLWithPath: fields["to"] as! String))
        return [:]
    }
}

@main @MainActor enum DataSaverTests {
    static func main() async throws {
        for chosen in [true, false] {
            for costly in [true, false] {
                precondition(DataSaver.sparing(chosen: chosen, expensive: costly, constrained: true))
                precondition(DataSaver.sparing(chosen: chosen, expensive: costly, constrained: false) == (chosen && costly))
            }
        }
        let model = Model(), faces = Faces()
        let folder = URL(fileURLWithPath: CommandLine.arguments[1])
        let media = model.media
        media.open(folder)
        faces.model = model
        faces.open(folder)
        func message(_ id: String) -> Message { Message(["id": id, "kind": "Image", "thread": "test"], me: "me") }
        faces.want("c:1")
        let held = await media.still(message("remote"))
        let small = await media.still(message("embedded"))
        let skipped = await media.sharp(message("remote"))
        precondition(held == nil && small != nil && skipped == nil && model.local == [true, true] && model.fetches == 0)
        let tapped = await media.still(message("remote"), automatic: false)
        let full = await media.sharp(message("remote"), automatic: false)
        precondition(tapped != nil && full != nil && model.local.last == false && model.fetches == 1)
        let cached = await media.file(message("remote"), automatic: true)
        precondition(cached != nil && model.fetches == 1)
        let refreshed = await media.file(message("remote"), reload: true)
        precondition(refreshed != nil && model.fetches == 2)
        // Re-check the network after discovering the real token and again after reserving a transfer.
        for stage in ["parts", "begin_transfer"] {
            model.sparing = false
            model.before = { if $0 == stage { model.sparing = true } }
            let late = await media.file(message(stage), automatic: true)
            precondition(late == nil && model.fetches == 2 && model.sparing)
        }
        precondition(model.ended == 3)
        model.before = nil
        try await Task.sleep(nanoseconds: 250_000_000)
        precondition(model.portraits == 0)
        model.sparing = false
        faces.changed()
        let allowed = await media.file(message("unrestricted"), automatic: true)
        precondition(allowed != nil && model.fetches == 3)
        for _ in 0..<100 where model.portraits == 0 { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(model.portraits == 1)
        let downloading = message("progress")
        let active = media.meter(for: downloading), idle = media.meter(for: message("idle"))
        precondition(active === media.meter(for: downloading))
        model.progressObserved = { active.fraction == 0.5 && idle.fraction == nil }
        let received = await media.file(downloading)
        precondition(received != nil && active.fraction == nil && idle.fraction == nil)
        print("Progress reached only the active download and cleared at completion")
        print("Data saver passed network policy, local previews, explicit load, retry, transfer guards and avatar refresh")
    }
}
