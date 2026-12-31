import Foundation

// Keep old observer closures so tests can deliberately deliver an event after its playback was retired.
// Delivery is on MainActor, as queue:.main guarantees on iOS. No audio or device is accessed.
final class NotificationCenter {
    private final class Observer: NSObject {
        let name: Notification.Name?
        let block: (Notification) -> Void
        init(_ name: Notification.Name?, _ block: @escaping (Notification) -> Void) {
            self.name = name
            self.block = block
        }
    }

    static let `default` = NotificationCenter()
    private var observers: [Observer] = []

    func addObserver(forName name: Notification.Name?, object: Any?, queue: OperationQueue?,
                     using block: @escaping (Notification) -> Void) -> NSObjectProtocol {
        let observer = Observer(name, block)
        observers.append(observer)
        return observer
    }

    func removeObserver(_ observer: Any) {
        guard let observer = observer as? Observer else { return }
        observers.removeAll { $0 === observer }
    }

    func snapshot(_ name: Notification.Name) -> [(Notification) -> Void] {
        observers.filter { $0.name == nil || $0.name == name }.map(\.block)
    }

    func post(name: Notification.Name, object: Any?, userInfo: [AnyHashable: Any]? = nil) {
        let event = Notification(name: name, object: object, userInfo: userInfo)
        for block in snapshot(name) { block(event) }
    }
}

// Reference-backed SwiftUI state lets an escaping production View closure see later view changes.
@propertyWrapper final class VoiceState<Value> {
    var wrappedValue: Value
    init(wrappedValue: Value) { self.wrappedValue = wrappedValue }
}

struct Message: Equatable { let id, thread: String }
enum Page: Equatable { case chat(String), media(String) }

@MainActor final class Calls { var active = false }

@MainActor final class Model {
    var account: String? = "first"
    var accountBusy = false
    var accountGeneration = 0
    var session: Int? = 1
    var inbox = "inbox"
    var hidden = false
    var tab = 0
    var way: [Page] = [.chat("thread")]
    let calls = Calls()
    var media = Media()
    var player = VoicePlayer()
    func isCurrentAccount(_ generation: Int) -> Bool { generation == accountGeneration && account != nil && !accountBusy }
}

@MainActor final class Media {
    struct Facts { let seconds: Double }
    var beforeFacts: (() -> Void)?
    func facts(_ message: Message) async -> Facts? {
        beforeFacts?()
        return Facts(seconds: 9)
    }
    var cached: [String: URL] = [:]
    var requests: [String] = []
    private var pending: [String: [CheckedContinuation<URL?, Never>]] = [:]
    func here(_ message: Message) -> URL? { cached[message.id] }
    func file(_ message: Message, quiet: Bool = false) async -> URL? {
        precondition(quiet, "A retired download must not announce an error over a different account or call")
        requests.append(message.id)
        return await withCheckedContinuation { pending[message.id, default: []].append($0) }
    }
    func answer(_ id: String, _ file: URL?) {
        guard var waiters = pending[id], !waiters.isEmpty else { return }
        let next = waiters.removeFirst()
        pending[id] = waiters.isEmpty ? nil : waiters
        next.resume(returning: file)
    }
    var pendingCount: Int { pending.values.reduce(0) { $0 + $1.count } }
}

@MainActor struct VoiceBubble {
    let model: Model
    let media: Media
    let player: VoicePlayer
    let message: Message
    let playback = VoicePlaybackRequest()
    @VoiceState var facts: Media.Facts? = nil
    @VoiceState var visible = true
    @VoiceState var appearance = UUID()
}
