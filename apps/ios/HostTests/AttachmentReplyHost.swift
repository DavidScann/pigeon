#if ATTACHMENT_REPLY_HOST
import Foundation

typealias Row = [String: Any]
enum Kind {
    case voice, sticker, gif, image, video, document
    var pictured: Bool { self == .image || self == .video || self == .gif }
}
enum Engine {
    struct Refused: Error { let code: String }
    @MainActor private static var next = 1_000
    @MainActor static func now(_ fields: Row) -> Row {
        precondition((fields["ask"] as? Row)?["new_send_id"] != nil, "Host tests must not open the engine")
        next += 1
        return ["id": String(next)]
    }
}
enum MessageBox { final class Hand {} }
struct Spot { let id: String }
struct Message {
    let id, thread: String
    var own = false
    var senderName: String? = "Synthetic sender"
    var short = "Synthetic quote"
    var body = "Synthetic body"
    var mine: String?
}

@MainActor final class Keep {
    let scope = UUID()
    struct Mention: Codable, Equatable { var person: String; var at: Int; var length: Int }
    struct Draft: Equatable { var text = ""; var mentions: [Mention] = []; var reply: String? }
    private var saved: [String: Draft] = [:]
    func draft(_ thread: String) -> Draft? { saved[thread] }
    func setDraft(_ draft: Draft, _ thread: String) { saved[thread] = draft }
}

@MainActor enum Toast {
    static var shown: [String] = []
    static var onSay: (() -> Void)?
    static func say(_ text: String) { shown.append(text); onSay?() }
}
struct UIImpactFeedbackGenerator {
    enum Style { case light }
    init(style: Style) {}
    func impactOccurred() {}
}

extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func number(_ key: String) -> Int { self[key] as? Int ?? 0 }
    func row(_ key: String) -> Row? { self[key] as? Row }
}

/// Every request stays in this object; no engine, session, or account is opened.
@MainActor final class Model {
    static let fallback = Model()
    struct Call {
        let operation, thread: String
        let fields: Row
        let slow: Bool
        var reply: String? { (operation == "file" ? fields["file"] as? Row : fields)?["reply"] as? String }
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
    var sends: [Call] { calls.filter { ["text", "file", "listed_sticker", "copy_sticker", "location"].contains($0.operation) } }

    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        precondition(["text", "file", "listed_sticker", "copy_sticker", "gif_file", "location", "large_emoji",
                      "composing", "saved_as", "upload_progress", "cancel_upload", "settle_set"].contains(operation))
        let call = Call(operation: operation, thread: thread, fields: fields.compactMapValues { $0 }, slow: slow)
        calls.append(call)
        if let answer { return try await answer(call) }
        return ["request": calls.count + 100]
    }
}

struct AttachmentReplyImage {
    struct Pixels { var width = 16, height = 12 }
    var cgImage: Pixels? = Pixels()
}
@MainActor enum FileType {
    static var forcedEnding: String?
    static func ending(_ url: URL) -> String? { forcedEnding ?? url.pathExtension }
}
@MainActor enum Maker {
    struct Trouble: Error { let words: String }
    static var prepare: ((URL) async throws -> OutFile)?
    static var failGIF = false
    static func file(_ url: URL, encrypted: Bool, hd: Bool, asFile: Bool, room: (String) -> URL?) async throws -> OutFile {
        if let prepare { return try await prepare(url) }
        let mime = asFile ? "application/octet-stream" : url.pathExtension == "jpg" ? "image/jpeg" : "application/pdf"
        return OutFile(path: url.path, name: url.lastPathComponent, mime: mime)
    }
    static func frame(_ url: URL) async -> AttachmentReplyImage? { AttachmentReplyImage() }
    static func thumbnail(_ image: AttachmentReplyImage, beside: URL) -> String? { nil }
    static func gif(_ url: URL, to: URL) async throws -> OutFile {
        if failGIF { throw Trouble(words: "Synthetic conversion failure") }
        return OutFile(path: to.path, name: "Animation.mp4", mime: "video/mp4", gif: true)
    }
}

// The runner adds the actual production method bodies to these small view shells.
@propertyWrapper struct AttachmentReplyState<Value> {
    final class Storage {
        var value: Value
        init(_ value: Value) { self.value = value }
    }
    let storage: Storage
    init(wrappedValue: Value) { storage = Storage(wrappedValue) }
    var wrappedValue: Value {
        get { storage.value }
        nonmutating set { storage.value = newValue }
    }
}
@MainActor final class PlaceFinder {
    struct Coordinate { let latitude, longitude: Double }
    var answer: (() async -> Coordinate?)?
    func find() async -> Coordinate? { await answer?() }
}
@MainActor struct Question {
    let yes: () async -> Void
    init(title: String, text: String, button: String, yes: @escaping () async -> Void) { self.yes = yes }
}
@MainActor struct AttachmentReplyComposer {
    var model: Model { outbox.model ?? Model.fallback }
    let outbox: Outbox, draft: Draft, keep: Keep, spot: Spot
    let finder = PlaceFinder()
    @AttachmentReplyState var asked: Question?
    @AttachmentReplyState var sent: () -> Void = {}
    init(_ outbox: Outbox, _ draft: Draft, _ keep: Keep, thread: String) {
        (self.outbox, self.draft, self.keep, self.spot) = (outbox, draft, keep, Spot(id: thread))
    }
}
@MainActor final class AttachmentReplySheets {
    let draft: Draft, keep: Keep, spot: Spot
    init(_ draft: Draft, _ keep: Keep, thread: String) { (self.draft, self.keep, self.spot) = (draft, keep, Spot(id: thread)) }
}
@MainActor final class AttachmentReplyFiles {
    let outbox: Outbox, files: [URL], spot: Spot, encrypted: Bool
    var reply: AttachmentReply?
    var sent: (AttachmentReply?) -> Void = { _ in }
    var initialCaption = ""
    var consumed: (String) -> Void = { _ in }
    var done: () -> Void = {}
    var dismiss: () -> Void = {}
    var caption = "", once = false, asFiles = false, busy = false, hd = false
    var edited: [URL: URL] = [:]
    var sending: Task<Void, Never>?
    init(_ outbox: Outbox, files: [URL], thread: String, encrypted: Bool, reply: AttachmentReply?) {
        (self.outbox, self.files, self.spot, self.encrypted, self.reply) = (outbox, files, Spot(id: thread), encrypted, reply)
    }
}
@MainActor enum StickerSendBridge {
    static func driver(model: Model, outbox: Outbox, thread: String) -> StickerSend.Driver? { nil }
}
@MainActor final class AttachmentReplyShelf {
    var stickerSending: Task<Void, Never>?
    struct Item { let id: Int; var name = "Synthetic sticker" }
    let outbox: Outbox, model: Model, spot: Spot, encrypted: Bool
    var reply: AttachmentReply?
    var sent: (AttachmentReply?) -> Void = { _ in }
    var dismiss: () -> Void = {}
    var gifs = false, busy = false
    init(_ outbox: Outbox, _ model: Model, thread: String, encrypted: Bool, reply: AttachmentReply?) {
        (self.outbox, self.model, self.spot, self.encrypted, self.reply) = (outbox, model, Spot(id: thread), encrypted, reply)
    }
}
#endif
