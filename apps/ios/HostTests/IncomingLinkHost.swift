import Foundation

// Only app/framework boundaries are substituted. The runner inserts Model's real URL
// entry point and privacy observer, plus JoinView's real current/showJoined/join methods.
struct Spot: Equatable { let id: String }
struct Person: Equatable { let id: String }
struct Invite: Equatable { let id: String }
enum Lists: Equatable { case requests }
enum Page: Equatable { case chat(Spot), list(Lists), settings }
typealias Row = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func words(_ key: String) -> String? { (self[key] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    func text(_ key: String) -> String { self[key] as? String ?? "" }
}
enum ChatShortcuts { @MainActor static func privacyChanged() {} }
enum Notices { @MainActor static func privacyChanged() {} }

@MainActor final class UIApplication {
    static let shared = UIApplication()
    var opened: [URL] = []
    func open(_ url: URL) async -> Bool { opened.append(url); return true }
}

@MainActor final class Model {
    struct Lookup: Equatable { let operation, value: String }
    var account: String? = "synthetic-owner"
    var accountBusy = false
    var accountGeneration = 1
    // INCOMING_LINK_HIDDEN
    var given: IncomingShare?
    var shareImport: Task<IncomingShare, Error>?
    // SHARE_DISCARD
    var incomingCompose = false
    var incomingLinkTask: Task<Void, Never>?
    var invited: Invite?
    var recipient: Person?
    var path: [Page] = []
    var menu: [Page] = []
    var tab = 0
    var online = true
    var sendingAllowed = true
    var spots: [String: Spot] = [:]
    var answers: [String: Row] = [:]
    private(set) var lookups: [Lookup] = []
    private(set) var shown: [Spot] = []
    private(set) var reloads = 0
    var beforeSpot: ((String) async -> Void)?
    var beforeAsk: ((String) async -> Void)?
    var beforeReload: (() async -> Void)?

    func isCurrentAccount(_ generation: Int) -> Bool { generation == accountGeneration && account != nil && !accountBusy }
    func requireSending() -> Bool { sendingAllowed }
    func spot(_ thread: String) async -> Spot? {
        let saved = spots[thread]
        lookups.append(Lookup(operation: "spot", value: thread))
        await beforeSpot?(thread)
        return saved
    }
    func ask(_ operation: String, _ fields: [String: Any?] = [:]) async throws -> Row {
        let saved = answers[operation] ?? [:]
        let value = fields["person"] as? String ?? fields["username"] as? String ?? fields["hash"] as? String
            ?? (fields["request"] as? Int).map(String.init) ?? ""
        lookups.append(Lookup(operation: operation, value: value))
        await beforeAsk?(operation)
        return saved
    }
    func reload() async { reloads += 1; await beforeReload?() }
    func show(_ spot: Spot) { shown.append(spot); tab = 0; path = [.chat(spot)] }
    // INCOMING_LINK_URL_FOLLOW
}

@MainActor final class IncomingLinkInviteHost {
    let model: Model
    let invite = Invite(id: "AbCd_-12")
    var busy = false
    var said = ""
    var over = false
    var generation: Int?
    var joining: Task<Void, Never>?
    private(set) var dismissed = false
    init(_ model: Model) { self.model = model }
    func dismiss() { dismissed = true }
    // INCOMING_LINK_INVITE_CURRENT
    // INCOMING_LINK_INVITE_SHOW
    // INCOMING_LINK_INVITE_JOIN
}

/// Captures stale bridge replies without a timer or actual IO.
@MainActor final class IncomingLinkPause {
    private var entered = false
    private var signal: CheckedContinuation<Void, Never>?
    private var continuation: CheckedContinuation<Void, Never>?
    func pause() async {
        entered = true
        await withCheckedContinuation { continuation in
            self.continuation = continuation
            signal?.resume(); signal = nil
        }
    }
    func started() async {
        if !entered { await withCheckedContinuation { signal = $0 } }
    }
    func release() { continuation?.resume(); continuation = nil }
}
