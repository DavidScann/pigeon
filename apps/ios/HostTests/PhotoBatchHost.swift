import Foundation

typealias Row = [String: Any]
enum Kind { case voice, sticker, gif, image, video, document }
enum Keep { struct Mention: Codable, Equatable { var person: String; var at, length: Int } }
struct Message { let id, thread: String; var mine: String? }
struct Spot { var id: String }
@MainActor enum Engine {
    struct Refused: Error { let code: String }
    private static var number = 100_000
    static func now(_ question: Row) -> Row { number += 1; return ["id": String(number)] }
}
@MainActor enum Toast {
    static var shown: [String] = []
    static func say(_ words: String) { shown.append(words) }
}
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func number(_ key: String) -> Int { self[key] as? Int ?? 0 }
    func row(_ key: String) -> Row? { self[key] as? Row }
}

/// An entirely local recording bridge: no library, account, or remote session is started.
@MainActor final class Model {
    struct Call {
        let operation, thread: String
        let fields: Row
        var file: Row { fields["file"] as? Row ?? [:] }
    }
    var session: Int? = 1
    var phase = "live"
    var sendingAllowed = true
    func requireSending() -> Bool {
        guard sendingAllowed else { Toast.say("Nothing was sent. Turn on Allow sending in Settings first."); return false }
        return true
    }
    private(set) var calls: [Call] = []
    private var number = 0
    var answer: ((Call) async throws -> Row?)?
    var files: [Call] { calls.filter { $0.operation == "file" } }
    var sets: [Call] { calls.filter { $0.operation == "settle_set" } }

    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        precondition(["file", "text", "settle_set", "saved_as", "upload_progress", "cancel_upload"].contains(operation))
        let call = Call(operation: operation, thread: thread, fields: fields.compactMapValues { $0 })
        calls.append(call)
        if let answer, let row = try await answer(call) { return row }
        if operation == "saved_as" { return ["saved": [:]] }
        if operation == "upload_progress" { return [:] }
        if operation == "cancel_upload" { return ["cancelled": true] }
        if operation == "settle_set" { return [:] }
        number += 1
        return ["request": number]
    }
}

@MainActor enum Maker {
    struct Trouble: Error { let words: String }
    static var make: ((URL, Bool, Bool, Bool, (String) -> URL?) async throws -> OutFile)?
    static func file(_ source: URL, encrypted: Bool, hd: Bool, asFile: Bool, room: (String) -> URL?) async throws -> OutFile {
        if let make { return try await make(source, encrypted, hd, asFile, room) }
        let destination = room(source.pathExtension)!
        try Data([1, 2, 3]).write(to: destination)
        let mime = asFile ? "application/octet-stream" : source.pathExtension == "mp4" ? "video/mp4" : source.pathExtension == "gif" ? "image/gif" : source.pathExtension == "pdf" ? "application/pdf" : "image/jpeg"
        return OutFile(path: destination.path, name: source.lastPathComponent, mime: mime)
    }
}

/// The runner inserts the exact production SendFiles.send method into this small view shell.
@MainActor final class PhotoBatchSheet {
    var outbox: Outbox, spot: Spot, files: [URL], encrypted: Bool
    var reply: AttachmentReply?
    var sent: (AttachmentReply?) -> Void = { _ in }
    var initialCaption = ""
    var consumed: (String) -> Void = { _ in }
    var done: () -> Void = {}
    var dismiss: () -> Void = {}
    var caption = "", busy = false, once = false, asFiles = false, hd = false
    var sending: Task<Void, Never>?
    var edited: [URL: URL] = [:]
    init(_ outbox: Outbox, files: [URL], encrypted: Bool = false, reply: AttachmentReply? = nil) {
        (self.outbox, self.files, self.spot, self.encrypted, self.reply) = (outbox, files, Spot(id: "room"), encrypted, reply)
    }
}
