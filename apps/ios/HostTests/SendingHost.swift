import SwiftUI

typealias Row = [String: Any]
struct Info {
    let row: Row
    init(_ row: Row) { self.row = row }
    var sendKind: Int { row.number("send_kind") }
    var encrypted: Bool { row["encrypted"] as? Bool == true }
    var held: Bool { row["held"] as? Bool == true }
    var blocked: Bool { row["blocked"] as? Bool == true }
    var known: Bool { row["known"] as? Bool == true }
}
enum Kind { case voice, sticker, gif, image, video, document }
struct Message {
    let id, thread: String
    var own = false, senderName: String? = "Synthetic sender", short = "Synthetic quote", body = "Synthetic body"
    var mine: String?
}
struct Spot { var id = "11" }
enum MessageBox { final class Hand {} }
@MainActor final class Keep {
    let scope = UUID()
    struct Mention: Codable, Equatable { var person: String; var at, length: Int }
    struct Draft: Equatable { var text = ""; var mentions: [Mention] = []; var reply: String? }
    private var drafts: [String: Draft] = [:]
    func draft(_ thread: String) -> Draft? { drafts[thread] }
    func setDraft(_ draft: Draft, _ thread: String) { drafts[thread] = draft }
}
@MainActor enum Toast {
    static var shown: [String] = []
    static func say(_ text: String) { shown.append(text) }
}
@MainActor enum Engine {
    struct Refused: Error { let code: String }
    static var queries: [Row] = []
    static var answer: ((Row) async throws -> Row)?
    static var applyWorks = true
    static var live: [Int: Bool] = [:]
    static var sharing: [Int: Bool] = [:]
    static var next: Int64 = 9_007_199_254_740_993
    static func now(_ query: Row) -> Row {
        precondition(JSONSerialization.isValidJSONObject(query))
        queries.append(query)
        if query["op"] as? String == "stop" { live[query["session"] as? Int ?? 0] = nil; return [:] }
        if (query["ask"] as? Row)?["new_send_id"] != nil { next += 1; return ["id": String(next)] }
        if let activity = (query["ask"] as? Row)?["activity"] as? Row {
            sharing[query["session"] as? Int ?? 0] = activity["share"] as? Bool
            return ["ok": true]
        }
        guard let choice = (query["ask"] as? Row)?["sending"] as? Row,
              let allowed = choice["allowed"] as? Bool, applyWorks else { return [:] }
        live[query["session"] as? Int ?? 0] = allowed
        return ["allowed": allowed]
    }
    static func ask(_ query: Row, slow: Bool = false) async throws -> Row {
        precondition(JSONSerialization.isValidJSONObject(query))
        queries.append(query)
        if let answer { return try await answer(query) }
        return ["request": queries.count + 100]
    }
    static var sends: [Row] { queries.filter { query in
        guard let ask = query["ask"] as? Row else { return false }
        return ask.keys.contains { ["text", "file", "large_emoji", "react", "edit", "listed_sticker", "copy_sticker", "location"].contains($0) }
    } }
    static func reset() { queries = []; answer = nil; applyWorks = true; live = [:]; sharing = [:] }
}
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func number(_ key: String) -> Int { self[key] as? Int ?? 0 }
    func row(_ key: String) -> Row? { self[key] as? Row }
}
enum AccountStore { struct Entry { let id: String; let cookies = "synthetic-cookie" } }
enum AccountLifecycle { enum Failure: Error { case start } }
enum Vault { static func chatKey(for account: String) throws -> String { "synthetic-key" } }
enum Choice {
    static let receipts = "share_activity"
    static func on(_ key: String, or fallback: Bool = false) -> Bool { UserDefaults.standard.object(forKey: key) as? Bool ?? fallback }
}
@MainActor final class UIApplication {
    enum State { case active, background }
    static let shared = UIApplication()
    var applicationState = State.active
    func beginBackgroundTask() -> Int { 1 }
    func endBackgroundTask(_ task: Int) {}
}
@MainActor enum Notices {
    static var failed: [String] = [], transitions = 0
    static func privacyChanged() { transitions += 1 }
    static func mayAnswer(_ model: Model) -> Bool { !model.hidden }
    static func unsent(_ thread: String) async { failed.append(thread) }
}
@MainActor final class Model {
    enum Outcome { case done, partial, failed, unknown, gone, refused }
    struct Calls { var active = false }
    struct Player { func stop() {} }
    var calls = Calls(), player = Player()
    var account: String? = "100", session: Int? = 1
    var inbox = "/synthetic/inbox.sqlite", phase = "live"
    var sendingAllowed = true, accountBusy = false, hidden = false
    var activitySharing = false, expired = false, encryption = "off"
    var actionRoutes = ActionRoutes()
    var life = 1, requestsInFlight = 0, lastChange = 0
    var changing = false, inAudioCall = false
    var online: Bool { phase == "live" }
    var connects = 0, disconnects = 0
    var whenConnecting: (() -> Void)?
    let outbox = Outbox()
    var viewed: [String] = []
    init(_ folder: URL) {
        outbox.model = self
        outbox.actionRoute = { _ in .init(route: .plain, revision: 0) }
        outbox.checkActionRoute = { _ in .plain }
        outbox.actionOnline = { [weak self] _ in self?.phase == "live" }
        outbox.open(folder)
    }
    static func folder(_ account: String) -> URL { URL(fileURLWithPath: "/synthetic/account-" + account) }
    func isCurrentAccount(_ generation: Int) -> Bool { life == generation && account != nil && !accountBusy }
    func connect() async { connects += 1; whenConnecting?() }
    func disconnect() async { disconnects += 1 }
    func reload() async {}
    func messagePage(_ thread: String, limit: Int) async -> (rows: [Message], cursor: String?)? {
        ([Message(id: "newest", thread: thread)], nil)
    }
    func viewed(_ thread: String, _ message: String, allowed: () -> Bool = { true }) async { if allowed() { viewed.append(message) } }
}
struct UIImpactFeedbackGenerator {
    enum Style { case light }
    init(style: Style) {}
    func impactOccurred() {}
}
enum Emoticons { static func found(_ text: String, closed: Bool, _ mentions: [Keep.Mention]) -> (NSRange, String)? { nil } }
@MainActor final class PlaceFinder {
    struct Coordinate { var latitude, longitude: Double }
    var answer: (() async -> Coordinate?)?
    func find() async -> Coordinate? { await answer?() }
}
@MainActor struct Question {
    let yes: () async -> Void
    init(title: String, text: String, button: String, yes: @escaping () async -> Void) { self.yes = yes }
}
enum VoiceRecordState { enum Mode { case held, handsFree } }
@MainActor final class Recorder {
    var showing = false, started = 0, stopped = 0, discarded = 0, finished = 0, played = 0, released = 0
    func start(at: URL, mode: VoiceRecordState.Mode) { started += 1 }
    func stop() { stopped += 1 }
    func discard() { discarded += 1 }
    func finish() -> OutFile? { finished += 1; return nil }
    func released(cancelled: Bool) -> OutFile? { released += 1; return nil }
    func togglePlayback() { played += 1 }
}
@propertyWrapper struct SendingState<Value> {
    final class Storage { var value: Value; init(_ value: Value) { self.value = value } }
    let storage: Storage
    init(wrappedValue: Value) { storage = Storage(wrappedValue) }
    var wrappedValue: Value { get { storage.value } nonmutating set { storage.value = newValue } }
}
@MainActor struct SendingComposer {
    let model: Model
    var outbox: Outbox { model.outbox }
    let draft = Draft(), keep = Keep(), recorder = Recorder(), finder = PlaceFinder()
    struct Chat { var kind: Int? = 1 }
    var chat = Chat(), spot = Spot()
    @SendingState var asked: Question?
    var linkCandidate: LinkDraft.Candidate?
    @SendingState var linkDraft = LinkDraft.State()
    @SendingState var sentCount = 0
    func sent() { sentCount += 1 }
    init(_ model: Model) { self.model = model }
}
