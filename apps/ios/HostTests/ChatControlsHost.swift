import Foundation

// No bridge, inbox, network or account is touched by this suite.
func pigeon_ask(_ pointer: UnsafePointer<UInt8>, _ length: Int) -> UnsafeMutablePointer<CChar>? {
    fatalError("Chat controls host tests must not call Rust")
}
func pigeon_free(_ pointer: UnsafeMutablePointer<CChar>) { fatalError("Unexpected bridge allocation") }
enum DrawnFace { static func alone(_ value: String) -> Bool { false } }

@MainActor enum Toast {
    static var messages: [String] = []
    static func say(_ message: String) { messages.append(message) }
}
@MainActor enum Notices {
    static var changes = 0
    static func muteChanged() { changes += 1 }
}

@MainActor final class ChatControlsKeep {
    struct Write: Equatable { let thread: String; let until: Double? }
    var muted: [String: Double] = [:]
    private(set) var writes: [Write] = []
    func mute(_ thread: String, until: Double?) {
        muted[thread] = until
        writes.append(Write(thread: thread, until: until))
    }
}

/// Only the surrounding services are replaced. The mute method is extracted from Model.swift.
@MainActor final class ChatControlsModel {
    struct Change: Equatable { let operation, thread, done: String; let until: Int? }
    var account: String? = "synthetic-owner"
    var accountBusy = false
    var online = true
    var life = 1
    var value: Info? = Info(["kind": 1, "folder": "inbox"])
    var beforeInfo: (() async -> Void)?
    var succeeds = true
    let keep = ChatControlsKeep()
    private(set) var reads = 0
    private(set) var changes: [Change] = []

    func info(_ thread: String) async -> Info? {
        reads += 1
        let snapshot = value
        if let beforeInfo { await beforeInfo() }
        return snapshot
    }

    @discardableResult
    func change(_ operation: String, _ fields: [String: Any?], in thread: String, done: String) async -> Bool {
        changes.append(Change(operation: operation, thread: thread, done: done, until: fields["until_ms"] as? Int))
        if succeeds { Toast.say(done) }
        return succeeds
    }
}
