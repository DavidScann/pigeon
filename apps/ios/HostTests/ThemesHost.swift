import Foundation

protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> { var wrappedValue: Value }
typealias Row = [String: Any]
enum Engine { struct Refused: Error { let code: String } }
enum ColorScheme { case light, dark }
struct Color: Equatable {
    let argb: Int
    static let primary = Self(argb: 0xff000000), secondary = Self(argb: 0xff808080)
}

final class UIImage {
    func jpegData(compressionQuality: Double) -> Data? { Data("image".utf8) }
}
enum Pictures {
    static func load(_ file: URL, edge: Int) async -> UIImage? {
        (try? Data(contentsOf: file)) == Data("image".utf8) ? UIImage() : nil
    }
    static func load(_ data: Data, edge: Int) async -> UIImage? { data == Data("image".utf8) ? UIImage() : nil }
}

@MainActor final class ThemeGate {
    private var continuation: CheckedContinuation<Row, Error>?
    var waiting: Bool { continuation != nil }
    func read() async throws -> Row { try await withCheckedThrowingContinuation { continuation = $0 } }
    func answer(_ row: Row) { let held = continuation; continuation = nil; held?.resume(returning: row) }
}

@MainActor final class Model {
    var online = false, sparing = false, accountGeneration = 1, active = true
    var session: Int? = 1
    var requests: [(String, [String: Any?], Bool)] = []
    var answer: ((String, [String: Any?]) async throws -> Row)?
    func isCurrentAccount(_ generation: Int) -> Bool { active && generation == accountGeneration }
    func ask(_ operation: String, _ fields: [String: Any?] = [:], slow: Bool = false) async throws -> Row {
        requests.append((operation, fields, slow))
        let row: Row
        if let answer { row = try await answer(operation, fields) }
        else { row = ["ok": true, "lines": [String]()] }
        // The production bridge crosses Foundation's JSON decoder before Looks sees a row.
        let data = try JSONSerialization.data(withJSONObject: row)
        return try JSONSerialization.jsonObject(with: data) as! Row
    }
    func count(_ operation: String, refresh: Bool? = nil) -> Int {
        requests.filter { $0.0 == operation && (refresh == nil || $0.1["refresh"] as? Bool == refresh) }.count
    }
}
