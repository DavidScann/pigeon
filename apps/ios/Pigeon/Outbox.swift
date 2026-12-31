import SwiftUI

/// A file on its way out. It lies in the outbox folder until it was sent.
struct OutFile: Codable, Equatable {
    var path, name, mime: String
    var caption = ""
    var width = 0, height = 0
    var thumbnail: String?
    var shape: [Int] = []
    var voice = false, gif = false, sticker = false, once = false

    var kind: Kind { voice ? .voice : sticker ? .sticker : gif ? .gif : mime.hasPrefix("image/") ? .image : mime.hasPrefix("video/") ? .video : .document }
}

/// What was sent and is not saved as a message yet. The box is free again at once: several can wait,
/// and each is handed over as soon as the connection takes it.
@MainActor final class Outbox: ObservableObject {
    enum State: String, Codable { case waiting, sending, sent, unsure, failed }

    struct Item: Codable, Identifiable, Equatable {
        var id = UUID()
        let thread: String
        var text = ""
        var mentions: [Keep.Mention] = []
        /// The exact approved preview, kept with this send through queuing, restarts and retries.
        var link: LinkDraft.Card?
        var reply: String?, replyName: String?, replyText: String?
        var file: OutFile?
        /// A large emoji's step, or 0.
        var size = 0
        var sticker: Int?
        /// A sticker of another message, as its chat and ID.
        var copied: [String]?
        var place: [Double]?
        var at = Date()
        var state = State.waiting
        var request: Int?
        var saved: String?
        var settled: Date?
        /// How far an upload is.
        var part: Double?
    }

    weak var model: Model?
    @Published private(set) var items: [Item] = []
    /// Reactions just chosen, by message, until the saved row says the same. Empty takes one back.
    @Published private(set) var reactions: [String: String] = [:]
    /// What to say when one of these requests fails.
    private var acts: [Int: (message: String, failed: String)] = [:]
    private var folder: URL?
    private var pumping = false
    /// How the items were when they were last written.
    private var written: [UUID: State] = [:]

    var busy: Bool { !acts.isEmpty || items.contains { $0.state == .waiting || $0.state == .sending } }

    func items(_ thread: String) -> [Item] { items.filter { $0.thread == thread } }

    func open(_ account: URL) {
        let folder = account.appendingPathComponent("outbox", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        self.folder = folder
        let kept = (try? Data(contentsOf: folder.appendingPathComponent("items.json"))).flatMap { try? JSONDecoder().decode([Item].self, from: $0) } ?? []
        // Nothing leaves by itself after a restart, and nobody knows about what was on its way.
        items = kept.filter { $0.state != .sent }.map { item in
            var item = item
            (item.request, item.part) = (nil, nil)
            if item.state == .waiting { item.state = .failed } else if item.state == .sending { item.state = .unsure }
            return item
        }
        let needed = Set(items.flatMap { [$0.file?.path, $0.file?.thumbnail].compactMap { $0.map { URL(fileURLWithPath: $0).lastPathComponent } } } + ["items.json"])
        // The app's folder can have moved with an update.
        for index in items.indices {
            if let path = items[index].file?.path { items[index].file?.path = folder.appendingPathComponent(URL(fileURLWithPath: path).lastPathComponent).path }
            if let path = items[index].file?.thumbnail { items[index].file?.thumbnail = folder.appendingPathComponent(URL(fileURLWithPath: path).lastPathComponent).path }
        }
        for file in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [] where !needed.contains(file) {
            try? FileManager.default.removeItem(at: folder.appendingPathComponent(file))
        }
        write()
    }

    func close() { (items, reactions, acts, written, folder) = ([], [:], [:], [:], nil) }

    func write() {
        guard let folder, let data = try? JSONEncoder().encode(items) else { return }
        try? data.write(to: folder.appendingPathComponent("items.json"), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        written = states
    }

    private var states: [UUID: State] { Dictionary(items.map { ($0.id, $0.state) }) { $1 } }

    /// Writes when something was sent, failed or went away. iOS can end the app at any time, and what was sent
    /// must not come back as failed.
    private func keep() { if states != written { write() } }

    /// Where a file to be sent can lie.
    func place(_ ending: String) -> URL? { folder?.appendingPathComponent(UUID().uuidString + (ending.isEmpty ? "" : "." + ending)) }

    // MARK: Sending

    func send(_ item: Item) {
        items.append(item)
        write()
        Task { await pump() }
    }

    func again(_ item: Item) {
        guard let index = items.firstIndex(where: { $0.id == item.id }), item.state == .failed || item.state == .unsure else { return }
        var fresh = items.remove(at: index)
        (fresh.state, fresh.request, fresh.saved, fresh.part, fresh.at) = (.waiting, nil, nil, nil, Date())
        send(fresh)
    }

    func forget(_ item: Item) {
        if let request = item.request, item.state == .sending { Task { _ = try? await model?.ask("cancel_upload", ["request": request]) } }
        drop(item.id)
        write()
    }

    private func drop(_ id: UUID) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        let item = items.remove(at: index)
        for path in [item.file?.path, item.file?.thumbnail].compactMap({ $0 }) where !items.contains(where: { $0.file?.path == path || $0.file?.thumbnail == path }) {
            try? FileManager.default.removeItem(atPath: path)
        }
    }

    /// Hands over what waits, oldest first in each chat. A refusal means nothing was sent, so it is tried again.
    func pump() async {
        guard !pumping, let model, model.session != nil, model.phase != "starting" else { giveUp(); return }
        pumping = true
        defer { pumping = false }
        let session = model.session
        var held = Set<String>()
        for item in items where item.state == .waiting && !held.contains(item.thread) {
            // Taken back while the ones before it were handed over, or the connection is gone.
            guard model.session == session else { break }
            guard items.contains(where: { $0.id == item.id && $0.state == .waiting }) else { continue }
            let result: Result<Row, Error>
            do { result = .success(try await hand(item, to: model)) } catch { result = .failure(error) }
            guard let index = items.firstIndex(where: { $0.id == item.id }) else {
                if case .success(let answer) = result, let request = answer["request"] as? Int, model.session == session { _ = try? await model.ask("cancel_upload", ["request": request]) }
                continue
            }
            switch result {
            case .success(let answer):
                items[index].request = answer["request"] as? Int
                // Of a session that ended, no news will come.
                items[index].state = model.session == session ? .sending : .unsure
                keep()
            case .failure(let error):
                held.insert(item.thread)
                let code = (error as? Engine.Refused)?.code ?? ""
                if !["refused", "no_session", "read_only", "read"].contains(code) { items[index].state = .failed }
            }
        }
        giveUp()
    }

    /// After a while without being taken, it is the person's turn.
    private func giveUp() {
        // A long upload before it is no reason to give up.
        guard !items.contains(where: { $0.state == .sending }) else { return }
        for index in items.indices where items[index].state == .waiting && items[index].at < Date().addingTimeInterval(-90) { items[index].state = .failed }
        keep()
    }

    private func hand(_ item: Item, to model: Model) async throws -> Row {
        if let file = item.file {
            var fields: Row = ["path": file.path, "name": file.name, "mime": file.mime, "caption": file.caption, "width": file.width, "height": file.height]
            if let thumbnail = file.thumbnail { fields["thumbnail"] = thumbnail }
            fields["shape"] = file.shape
            for (key, on) in [("voice", file.voice), ("gif", file.gif), ("sticker", file.sticker), ("once", file.once)] { fields[key] = on }
            fields["reply"] = item.reply
            return try await model.ask("file", ["file": fields], in: item.thread, slow: true)
        }
        if let sticker = item.sticker { return try await model.ask("listed_sticker", ["sticker": sticker, "reply": item.reply], in: item.thread, slow: true) }
        if let copied = item.copied, copied.count == 2 {
            return try await model.ask("copy_sticker", ["source": copied[0], "message": copied[1], "reply": item.reply], in: item.thread, slow: true)
        }
        if let place = item.place, place.count == 2 { return try await model.ask("location", ["latitude": place[0], "longitude": place[1]], in: item.thread) }
        if item.size > 0 { return try await model.ask("large_emoji", ["emoji": item.text, "size": item.size], in: item.thread) }
        let card = item.link.flatMap { $0.fits(item.text, mentions: !item.mentions.isEmpty) ? $0 : nil }
        var picture: URL?
        if let thumbnail = card?.thumbnail, thumbnail.valid, let file = place("jpg"),
           (try? thumbnail.jpeg.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])) != nil { picture = file }
        // Rust reads this JPEG before accepting the request. The durable copy stays in the item.
        defer { if let picture { try? FileManager.default.removeItem(at: picture) } }
        let fields = LinkDraft.textFields(item.text, reply: item.reply,
            mentions: item.mentions.map { ["person": $0.person, "at": $0.at, "length": $0.length] as Row },
            card: card, picture: picture?.path)
        return try await model.ask("text", fields, in: item.thread, slow: card != nil)
    }

    // MARK: Changing a message

    /// Asks for a change of one message. Says `failed` when it did not happen.
    @discardableResult
    func act(_ what: String, _ fields: [String: Any?], message: String, in thread: String, failed: String) async -> Bool {
        let session = model?.session
        guard let model, let request = (try? await model.ask(what, fields, in: thread))?["request"] as? Int, model.session == session else { Toast.say(failed); return false }
        acts[request] = (message, failed)
        return true
    }

    /// Chooses a reaction, or takes the same one back.
    func react(_ emoji: String, to message: Message) {
        let next = Emoji.same(emoji, mine(message)) ? "" : emoji
        reactions[message.id] = next
        Task {
            if await !act("react", ["message": message.id, "emoji": next], message: message.id, in: message.thread, failed: "Couldn’t react") {
                reactions[message.id] = nil
            }
        }
    }

    /// The account's own reaction as it looks now.
    func mine(_ message: Message) -> String { reactions[message.id] ?? message.mine ?? "" }

    /// The rows were read again: what they show need not be pretended any more.
    func read(_ rows: [Message]) {
        let ids = Set(rows.map(\.id))
        for item in items where item.state == .sent && (item.saved.map(ids.contains) ?? false) { drop(item.id) }
        keep()
        for row in rows { if let chosen = reactions[row.id], Emoji.same(chosen, row.mine ?? "") { reactions[row.id] = nil } }
    }

    // MARK: Settling

    /// The session ended, so nothing will hear of these any more.
    func lost() {
        for index in items.indices where items[index].state == .sending { (items[index].state, items[index].part) = (.unsure, nil) }
        keep()
        acts = [:]
        reactions = [:]
    }

    func settle(_ sends: [Row]) async {
        for item in items where item.state == .sent && (item.settled ?? .distantPast) < Date().addingTimeInterval(-8) { drop(item.id) }
        guard busy || items.contains(where: { $0.state == .sent }) else { return }
        for row in sends {
            guard let request = row["request"] as? Int else { continue }
            let state = row.text("state"), index = items.firstIndex { $0.request == request && $0.state == .sending }
            switch state {
            case "confirmed":
                if let index { (items[index].state, items[index].settled, items[index].part) = (.sent, Date(), nil) }
                acts[request] = nil
            case "unconfirmed":
                if let index { (items[index].state, items[index].part) = (.unsure, nil) }
                if acts.removeValue(forKey: request) != nil { Toast.say("Messenger has not confirmed this. It may or may not have happened.") }
            case "failed", "rejected", "not_sent":
                if let index { (items[index].state, items[index].part) = (.failed, nil) }
                if let act = acts.removeValue(forKey: request) { reactions[act.message] = nil; Toast.say(act.failed) }
            default: break
            }
        }
        keep()
        guard let model else { return }
        let asked = items.filter { $0.request != nil && $0.saved == nil && ($0.state == .sending || $0.state == .sent) }.compactMap(\.request)
        if !asked.isEmpty, let found = (try? await model.ask("saved_as", ["requests": asked]))?.row("saved") {
            for index in items.indices { if let request = items[index].request, let id = found["\(request)"] as? String { items[index].saved = id } }
        }
        for item in items where item.state == .sending && item.file != nil {
            guard let request = item.request, let progress = try? await model.ask("upload_progress", ["request": request]),
                  let index = items.firstIndex(where: { $0.id == item.id }) else { continue }
            let total = progress.number("total")
            let part = total > 0 ? Double(progress.number("done")) / Double(total) : nil
            if items[index].part != part { items[index].part = part }
        }
    }
}

enum Emoji {
    static let quick = ["❤️", "😆", "😮", "😢", "😡", "👍"]

    /// The same one, however its presentation was saved.
    static func same(_ a: String, _ b: String) -> Bool { a.replacingOccurrences(of: "\u{fe0f}", with: "") == b.replacingOccurrences(of: "\u{fe0f}", with: "") }

    /// From the saved "❤️ 2 😆 1" what a bubble shows: each kind once, then how many in all when it is more than one.
    static func line(_ saved: String, mine: String?, chosen: String?) -> String {
        var kinds: [(emoji: String, count: Int)] = []
        for part in saved.split(separator: " ").map(String.init) {
            if let count = Int(part), !kinds.isEmpty { kinds[kinds.count - 1].count = count } else { kinds.append((emoji: part, count: 1)) }
        }
        if let chosen, !same(chosen, mine ?? "") {
            if let mine, let at = kinds.firstIndex(where: { same($0.emoji, mine) }) { kinds[at].count -= 1 }
            if !chosen.isEmpty { if let at = kinds.firstIndex(where: { same($0.emoji, chosen) }) { kinds[at].count += 1 } else { kinds.append((emoji: chosen, count: 1)) } }
        }
        kinds.removeAll { $0.count < 1 }
        let all = kinds.reduce(0) { $0 + $1.count }
        return kinds.map(\.emoji).joined() + (all > 1 ? " \(all)" : "")
    }
}
