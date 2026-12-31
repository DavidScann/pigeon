#if LINK_DRAFT_OUTBOX_HOST
import Foundation

typealias Row = [String: Any]
enum Kind { case voice, sticker, gif, image, video, document }
enum Engine {
    struct Refused: Error { let code: String }
    @MainActor private static var next = 1_000
    @MainActor static func now(_ fields: Row) -> Row {
        precondition((fields["ask"] as? Row)?["new_send_id"] != nil, "Host tests must not open the engine")
        next += 1
        return ["id": String(next)]
    }
}
enum Keep { struct Mention: Codable, Equatable { var person: String; var at: Int; var length: Int } }
struct Message { let id, thread: String; var mine: String? }
enum Toast { static func say(_ text: String) {} }

extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func number(_ key: String) -> Int { self[key] as? Int ?? 0 }
    func row(_ key: String) -> Row? { self[key] as? Row }
}

/// Records the bridge boundary synchronously, including bytes present while Rust would read a thumbnail.
@MainActor final class Model {
    struct Call {
        let operation, thread: String
        let fields: Row
        let slow: Bool
        let thumbnail: Data?
    }

    var session: Int? = 1
    var phase = "live"
    var sendingAllowed = true
    func requireSending() -> Bool {
        guard sendingAllowed else { Toast.say("Nothing was sent. Turn on Allow sending in Settings first."); return false }
        return true
    }
    private(set) var calls: [Call] = []
    var answer: ((Call) async throws -> Row)?

    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        precondition(["text", "file", "cancel_upload", "saved_as", "upload_progress", "large_emoji", "listed_sticker", "copy_sticker", "location"].contains(operation), "Unexpected bridge operation: \(operation)")
        let fields = fields.compactMapValues { $0 }
        let path = (fields["card"] as? Row)?["picture"] as? String
        let data = path.flatMap { try? Data(contentsOf: URL(fileURLWithPath: $0)) }
        let call = Call(operation: operation, thread: thread, fields: fields, slow: slow, thumbnail: data)
        calls.append(call)
        if let answer { return try await answer(call) }
        return ["request": calls.count + 100]
    }
}
#endif
