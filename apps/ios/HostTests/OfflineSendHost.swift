#if OFFLINE_SEND_HOST
import Foundation

typealias Row = [String: Any]
enum Kind { case voice, sticker, gif, image, video, document }
enum Keep { struct Mention: Codable, Equatable { var person: String; var at: Int; var length: Int } }
struct Message { let id, thread: String; var mine: String? }

/// ID generation is local and synchronous, just as Engine.now's new_send_id question is in production.
@MainActor enum Engine {
    struct Refused: Error { let code: String }
    static var ids: Int64 = 9_007_199_254_740_993
    static var makesIDs = true
    static func now(_ question: Row) -> Row {
        precondition(JSONSerialization.isValidJSONObject(question), "The real engine must be able to serialize this question")
        precondition(question["op"] as? String == "chat" &&
            (question["ask"] as? Row)?["new_send_id"] != nil)
        guard makesIDs else { return [:] }
        ids += 1
        return ["id": String(ids)]
    }
}

@MainActor enum Toast {
    static var shown: [String] = []
    static func say(_ text: String) { shown.append(text) }
}

extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func number(_ key: String) -> Int { self[key] as? Int ?? 0 }
    func row(_ key: String) -> Row? { self[key] as? Row }
}

/// A synthetic bridge, with deliberate suspension and refusal hooks. It never starts any client.
@MainActor final class Model {
    struct Call { let operation, thread: String; let fields: Row }
    var session: Int? = 1
    var phase = "live"
    var sendingAllowed = true
    func requireSending() -> Bool {
        guard sendingAllowed else { Toast.say("Nothing was sent. Turn on Allow sending in Settings first."); return false }
        return true
    }
    private(set) var calls: [Call] = []
    var answer: ((Call) async throws -> Row)?
    var sends: [Call] { calls.filter { ["text", "large_emoji"].contains($0.operation) } }
    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        let call = Call(operation: operation, thread: thread, fields: fields.compactMapValues { $0 })
        calls.append(call)
        if let answer { return try await answer(call) }
        return ["request": calls.count + 100]
    }
}
#endif
