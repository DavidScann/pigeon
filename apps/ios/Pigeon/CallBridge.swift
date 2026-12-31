import Foundation

struct CallBridgeError: Error { let code: String }

/// Controls and blocking news run away from the UI and the audio callbacks, on separate queues.
enum CallBridge {
    private static let controls = DispatchQueue(label: "call.controls", qos: .userInitiated)
    private static let news = DispatchQueue(label: "call.news", qos: .userInitiated)

    static func ask(_ question: [String: Any], waiting: Bool = false) async throws -> [String: Any] {
        guard JSONSerialization.isValidJSONObject(question) else { throw CallBridgeError(code: "question") }
        let data = try JSONSerialization.data(withJSONObject: question)
        return try await withCheckedThrowingContinuation { next in
            (waiting ? news : controls).async { next.resume(with: Result { try answer(data) }) }
        }
    }

    static func tell(_ question: [String: Any]) {
        guard JSONSerialization.isValidJSONObject(question), let data = try? JSONSerialization.data(withJSONObject: question) else { return }
        controls.async { _ = try? answer(data) }
    }

    /// No blocking network operation: invalidates the handle before a late callback can reuse it.
    static func end(_ handle: UInt64) { if handle != 0 { pigeon_call_end(handle) } }

    private static func answer(_ question: Data) throws -> [String: Any] {
        let pointer = question.withUnsafeBytes { bytes -> UnsafeMutablePointer<CChar>? in
            guard let base = bytes.bindMemory(to: UInt8.self).baseAddress else { return nil }
            return pigeon_call_ask(base, bytes.count)
        }
        guard let pointer else { throw CallBridgeError(code: "question") }
        defer { pigeon_free(pointer) }
        let data = Data(bytes: pointer, count: strlen(pointer))
        guard let row = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw CallBridgeError(code: "answer") }
        guard row["ok"] as? Bool == true else { throw CallBridgeError(code: row["error"] as? String ?? "answer") }
        return row
    }
}
