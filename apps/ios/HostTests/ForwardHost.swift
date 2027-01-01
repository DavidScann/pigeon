import Foundation

// Only platform/account/media boundaries are faked; the forward models, coordinator and bridge payloads are production.
func pigeon_ask(_ pointer: UnsafePointer<UInt8>, _ length: Int) -> UnsafeMutablePointer<CChar>? {
    let question = try! JSONSerialization.jsonObject(with: Data(bytes: pointer, count: length)) as! Row
    precondition(question.row("ask")?.row("end_transfer") != nil, "Only local transfer cleanup may call the C host stub")
    return strdup("{\"ok\":true}")
}
func pigeon_free(_ pointer: UnsafeMutablePointer<CChar>) { free(pointer) }
enum DrawnFace { static func alone(_ value: String) -> Bool { false } }

@MainActor final class Outbox {
    let forwarding = ForwardDelivery()
    var fileContext = UUID()
    let directory: URL
    init(_ directory: URL) { self.directory = directory; forwarding.open(directory) }
    func place(_ ending: String) -> URL? { directory.appendingPathComponent(UUID().uuidString + "." + ending) }
}
@MainActor final class Model {
    var sendingAllowed = true
    struct Call { let op, thread: String; let fields: Row }
    var account: String? = "100", session: Int? = 1
    var inbox = "/generated/inbox.sqlite"
    var hidden = false, generation = 1
    var accountGeneration: Int { generation }
    func isCurrentAccount(_ expected: Int) -> Bool { expected == generation && account != nil }
    var kinds: [String: Int] = ["plain": 1, "sealed": 2]
    var calls: [Call] = []
    var answer: ((Call) async throws -> Row)?
    func info(_ thread: String) async -> Info? { Info(["send_kind": kinds[thread] ?? 0]) }
    func ask(_ op: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        let call = Call(op: op, thread: thread, fields: fields.compactMapValues { $0 })
        calls.append(call)
        guard let answer else { throw Engine.Refused(code: "refused") }
        return try await answer(call)
    }
}
enum FileType {
    static func ending(_ file: URL) -> String? {
        guard let data = try? Data(contentsOf: file) else { return nil }
        if data.starts(with: Data("OggS".utf8)) { return "ogg" }
        if data.starts(with: Data("caff".utf8)) { return "caf" }
        return file.pathExtension.isEmpty ? nil : file.pathExtension
    }
    static func name(_ text: String, of kind: Kind, at file: URL) -> String { text.isEmpty ? "File." + (ending(file) ?? "bin") : text }
}
enum Maker {
    struct Trouble: Error { let words: String }
    static let plainMost = 25_000_000, sealedMost = 100_000_000
    @MainActor static func file(_ source: URL, encrypted: Bool, hd: Bool = false, asFile: Bool = false, room: (String) -> URL?) async throws -> OutFile {
        guard let to = room(source.pathExtension) else { throw Trouble(words: "No room") }
        try FileManager.default.copyItem(at: source, to: to)
        return OutFile(path: to.path, name: source.lastPathComponent, mime: !asFile && source.pathExtension == "jpg" ? "image/jpeg" : "application/octet-stream")
    }
}
