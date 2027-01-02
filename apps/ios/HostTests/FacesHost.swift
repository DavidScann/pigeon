import Foundation

protocol ObservableObject: AnyObject {}
final class FacePublications { var count = 0 }
@propertyWrapper struct Published<Value> {
    var wrappedValue: Value { didSet { projectedValue.count += 1 } }
    let projectedValue = FacePublications()
}
final class UIImage {
    let value: String
    init(_ value: String) { self.value = value }
}
typealias Row = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func row(_ key: String) -> Row? { self[key] as? Row }
}
enum Engine { struct Refused: Error { let code: String } }

@MainActor enum Pictures {
    static var edges: [Int] = []
    static var before: ((URL) async -> Void)?
    static func load(_ file: URL, edge: Int) async -> UIImage? {
        edges.append(edge)
        // Capture before suspension, as an ImageIO worker can retain decoded old bytes.
        let data = try? Data(contentsOf: file)
        await before?(file)
        guard let data, let text = String(data: data, encoding: .utf8), text.hasPrefix("image:") else { return nil }
        return UIImage(String(text.dropFirst(6)))
    }
}

@MainActor final class FaceClock {
    var date = Date(timeIntervalSince1970: 1_798_761_600)
}

/// Deliberately ignores cancellation, as the synchronous native request does.
@MainActor final class FaceGate {
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var opened = false
    private(set) var arrivals = 0
    func hold() async {
        arrivals += 1
        if opened { return }
        await withCheckedContinuation { waiting.append($0) }
    }
    func release() {
        opened = true
        let all = waiting
        waiting = []
        all.forEach { $0.resume() }
    }
}

@MainActor final class Model {
    var sparing = false, online = true, accountBusy = false
    var session: Int? = 1
    var accountGeneration = 1
    var versions: [String: String] = [:]
    var bytes: [String: Data] = [:]
    var failures: [String: Int] = [:]
    var beforeVersions: (([String]) async -> Void)?
    var beforePicture: ((String, URL) async -> Void)?
    var extraVersions: [String: Any] = [:]
    private(set) var questions: [[String]] = []
    private(set) var portraits: [String] = [], destinations: [URL] = []
    private(set) var active = 0, maximumActive = 0

    func isCurrentAccount(_ generation: Int) -> Bool { accountGeneration == generation && !accountBusy }

    // No implicit account/session checks here: production Faces must guard every await itself.
    func ask(_ op: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        switch op {
        case "picture_versions":
            precondition(!slow)
            let keys = fields["keys"] as! [String]
            questions.append(keys)
            let snapshot: Row = versions.filter { keys.contains($0.key) }.mapValues { $0 as Any }
            await beforeVersions?(keys)
            return ["versions": snapshot.merging(extraVersions) { _, extra in extra }]
        case "picture":
            precondition(slow && session != nil)
            let key = fields["key"] as! String
            let to = URL(fileURLWithPath: fields["to"] as! String)
            let data = bytes[key] ?? Data("image:\(key)-\(versions[key] ?? "missing")".utf8)
            portraits.append(key); destinations.append(to)
            active += 1; maximumActive = max(maximumActive, active)
            defer { active -= 1 }
            await beforePicture?(key, to)
            if failures[key, default: 0] > 0 {
                failures[key, default: 0] -= 1
                throw Engine.Refused(code: "fetch")
            }
            try data.write(to: to)
            return [:]
        default: fatalError("Unexpected Faces operation \(op)")
        }
    }
}
