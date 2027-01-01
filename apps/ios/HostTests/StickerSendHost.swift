#if STICKER_SEND_HOST
import Foundation

typealias Row = [String: Any]
enum Kind { case image, video, gif, sticker, voice, document }
struct Spot { let id: String }

@MainActor final class Outbox {
    struct Item {
        let thread: String
        var reply: String?, replyName: String?, replyText: String?
        var file: OutFile?
        var sticker: Int?
        var copied: [String]?
    }
    final class Forwarding { var context = 0 }
    let forwarding = Forwarding()
    let root: URL
    var accepts = true
    var places = 0
    var failPlace: Int?
    var items: [Item] = []
    init(_ root: URL) { self.root = root; try! FileManager.default.createDirectory(at: root, withIntermediateDirectories: true) }
    func place(_ ending: String) -> URL? {
        places += 1
        guard places != failPlace else { return nil }
        return root.appendingPathComponent(UUID().uuidString + "." + ending)
    }
    func send(_ item: Item) -> Bool {
        guard accepts else { return false }
        items.append(item)
        return true
    }
}

@MainActor enum Toast {
    static var shown: [String] = []
    static func say(_ words: String) { shown.append(words) }
}
@MainActor final class Model {
    struct Call { let operation, thread: String; let fields: Row; let slow: Bool }
    struct Info { let sendKind: Int }
    var outbox: Outbox
    var account: String? = "synthetic-owner"
    var session: Int? = 17
    var accountGeneration = 1
    var available = true, sendingAllowed = true, hidden = false
    var route = 2, reads = 0
    var calls: [Call] = []
    var answer: ((Call) async throws -> Void)?
    var information: ((Int) async -> Int?)?
    init(_ box: Outbox) { outbox = box }
    func isCurrentAccount(_ generation: Int) -> Bool { generation == accountGeneration && available && account != nil }
    func requireSending() -> Bool { sendingAllowed }
    func info(_ thread: String) async -> Info? {
        precondition(thread == "destination")
        reads += 1
        let kind: Int?
        if let information { kind = await information(reads) } else { kind = route }
        return kind.map { Info(sendKind: $0) }
    }
    func ask(_ operation: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        precondition(["sticker_picture", "sticker_file", "gif_file"].contains(operation), "No live bridge exists in this harness")
        let call = Call(operation: operation, thread: thread, fields: fields.compactMapValues { $0 }, slow: slow)
        calls.append(call)
        if let answer { try await answer(call) } else { try StickerSendTests.webp.write(to: URL(fileURLWithPath: call.fields["to"] as! String)) }
        return [:]
    }
}

/// Only platform decoding/encoding is replaced; file selection, route and ownership are production code.
@MainActor enum StickerSendImageIO {
    static var dimensions: StickerSend.Picture? = .init(width: 512, height: 384)
    static var decoding: ((URL) async -> StickerSend.Picture?)?
    static var conversion: ((URL, URL) async throws -> Void)?
    static var conversions = 0
    static func reset() { dimensions = .init(width: 512, height: 384); decoding = nil; conversion = nil; conversions = 0; Toast.shown = [] }
    static func picture(_ url: URL) async -> StickerSend.Picture? {
        if let decoding { return await decoding(url) }
        return dimensions
    }
    static func convert(_ source: URL, _ destination: URL) async throws {
        conversions += 1
        if let conversion { try await conversion(source, destination) }
        else { try StickerSendTests.webp.write(to: destination) }
    }
}

struct StickerImage {
    struct Pixels { let width = 64, height = 48 }
    var cgImage: Pixels? = Pixels()
}
enum FileType { static func ending(_ url: URL) -> String? { url.pathExtension } }
enum Maker {
    static func frame(_ url: URL) async -> StickerImage? { nil }
    static func thumbnail(_ image: StickerImage, beside url: URL) -> String? { nil }
    static func gif(_ source: URL, to url: URL) async throws -> OutFile { OutFile(path: url.path, name: "Animation.mp4", mime: "video/mp4", gif: true) }
}
enum PhotoBatch {
    struct Selection {
        let files: [OutFile], text: String
        func discard() { for file in files { try? FileManager.default.removeItem(atPath: file.path) } }
    }
}

@MainActor final class StickerSendShelf {
    struct Item { let id: Int }
    let model: Model, outbox: Outbox, spot = Spot(id: "destination"), encrypted: Bool
    var reply: AttachmentReply?
    var sent: (AttachmentReply?) -> Void = { _ in }
    var dismiss: () -> Void = {}
    var busy = false, gifs = false
    var stickerSending: Task<Void, Never>?
    init(_ model: Model, encrypted: Bool) { self.model = model; outbox = model.outbox; self.encrypted = encrypted }
}
#endif
