import SwiftUI

/// A file on its way out. It lies in the outbox folder until it was sent.
struct OutFile: Codable, Equatable {
    /// The bridge calls this a set. Plain chats join its uploads into one message.
    struct Batch: Codable, Equatable {
        var id: String
        var size, index: Int
        var joined: Bool

        var fields: [String: Any] { ["id": id, "size": size, "index": index] }
    }

    var path, name, mime: String
    var caption = ""
    var width = 0, height = 0
    var thumbnail: String?
    var shape: [Int] = []
    var voice = false, gif = false, sticker = false, once = false
    var batch: Batch?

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
        /// The protocol ID of this text, distinct from a session's request and the local row's UUID.
        var sendID: String?
        /// Nil on legacy rows. False permits retry of this durably queued attempt.
        var textAttempted: Bool?
        var textTries: Int?
        var textNextTry: Date?
        var saved: String?
        var settled: Date?
        /// How far an upload is.
        var part: Double?

        var isText: Bool { file == nil && sticker == nil && copied == nil && place == nil }
    }

    weak var model: Model?
    /// Forward sheets track confirmations independently of ordinary text and photo batches.
    let forwarding = ForwardDelivery()
    @Published private(set) var items: [Item] = []
    /// Reactions just chosen, by message, until the saved row says the same. Empty takes one back.
    @Published private(set) var reactions: [String: String] = [:]
    /// What to say when one of these requests fails.
    private var acts: [Int: (message: String, failed: String)] = [:]
    private var folder: URL?
    private var pumping: UUID?
    private struct PhotoKey: Hashable { let thread, id: String }
    /// Held uploads consume no upload slot; all of this bookkeeping belongs to the current session.
    private var photoHolds = Set<UUID>()
    private var photoSettled = Set<PhotoKey>()
    private var photoAborted = Set<PhotoKey>()
    private var photoDropped: [Int: (key: PhotoKey, moving: Bool)] = [:]
    private var photoHanding: [UUID: PhotoKey] = [:]
    private struct UnknownFileHandover: Error {}
    /// Invalidates work suspended while this outbox was closed or opened for another account.
    private var life = UUID()
    /// How the items were when they were last written.
    private var written: [Item]?
    /// Android's limit for a text that genuinely still waits for a connection.
    private static let textWait: TimeInterval = 24 * 60 * 60
    private static let textTries = 8

    var busy: Bool { forwarding.busy || !acts.isEmpty || !photoAborted.isEmpty || items.contains { $0.state == .waiting || $0.state == .sending } }

    /// A preparing sheet must not enqueue into an outbox that has since closed or reopened.
    var fileContext: UUID { life }

    func items(_ thread: String) -> [Item] { items.filter { $0.thread == thread } }

    func open(_ account: URL) {
        forwarding.open(account)
        clearPhotoBatches()
        life = UUID()
        pumping = nil
        written = nil
        let folder = account.appendingPathComponent("outbox", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        self.folder = folder
        let kept: [Item]
        do { kept = try JSONDecoder().decode([Item].self, from: Data(contentsOf: folder.appendingPathComponent("items.json"))) }
        catch let error as CocoaError where error.code == .fileReadNoSuchFile { kept = [] }
        catch {
            // An unreadable journal is not an empty queue. Preserve it, and require a clean open
            // before a new text can be persisted or any waiting one can resume.
            (items, self.folder) = ([], nil)
            Toast.say("Couldn’t open saved outgoing messages. Reopen the account before sending.")
            return
        }
        // Only a modern text with durable permission to wait can resume after a restart.
        items = kept.filter { $0.state != .sent }.map { item in
            var item = item
            (item.request, item.part) = (nil, nil)
            if item.state == .sending { item.state = .unsure }
            // Older versions saved `waiting` until after handover returned. With no durable
            // attempt marker, that text may already have left and needs the uncertainty prompt.
            else if item.state == .waiting && item.isText && item.textAttempted == nil { item.state = .unsure }
            else if item.state == .waiting && !Self.mayWait(item) { item.state = .failed }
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

    func close() {
        forwarding.close()
        clearPhotoBatches()
        life = UUID()
        pumping = nil
        (items, reactions, acts, written, folder) = ([], [:], [:], nil, nil)
    }

    @discardableResult func write() -> Bool {
        guard let folder, let data = try? JSONEncoder().encode(items) else { return false }
        do { try data.write(to: folder.appendingPathComponent("items.json"), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]) }
        catch { return false }
        written = items
        return true
    }

    /// Writes when something was sent, failed or went away. iOS can end the app at any time, and what was sent
    /// must not come back as failed.
    @discardableResult private func keep() -> Bool { items == written || write() }

    private static func validID(_ id: String?) -> Bool {
        guard let id, let number = Int64(id), number > 0 else { return false }
        return String(number) == id
    }

    private static func newID() -> String? {
        let id = Engine.now(["op": "chat", "inbox": "", "account": "", "ask": ["new_send_id": [:]]])["id"] as? String
        return validID(id) ? id : nil
    }

    private static func mayWait(_ item: Item, now: Date = Date()) -> Bool {
        let age = now.timeIntervalSince(item.at), tries = item.textTries ?? 0
        return item.isText && item.textAttempted == false && validID(item.sendID)
            && age.isFinite && age >= 0 && age <= textWait && tries >= 0 && tries < textTries
    }

    /// Android's transient transport failures, restricted to outcomes that prove nothing was sent.
    private static func textNeverSent(_ state: String, _ reason: String) -> Bool {
        if state == "failed" { return ["never_left", "not_sent"].contains(reason) }
        return state == "not_sent" && ["not_online", "not_connected", "device_lookup_failed", "device_lookup_timed_out",
            "bundle_timed_out", "connection_closed", "transmit_failed", "upload_failed", "never_left", "not_sent"].contains(reason)
    }

    private func waitText(_ index: Int, counting: Bool) {
        let tries = min(max(items[index].textTries ?? 0, 0), Self.textTries) + (counting ? 1 : 0)
        items[index].textTries = tries
        items[index].textNextTry = Date().addingTimeInterval(Double(1 << min(max(tries - 1, 0), 5)))
        items[index].textAttempted = false
        (items[index].request, items[index].saved, items[index].part) = (nil, nil, nil)
        items[index].state = Self.mayWait(items[index]) ? .waiting : .failed
        if !keep() && items[index].state == .waiting { items[index].state = .failed }
    }

    /// Where a file to be sent can lie.
    func place(_ ending: String) -> URL? { folder?.appendingPathComponent(UUID().uuidString + (ending.isEmpty ? "" : "." + ending)) }

    // MARK: Sending

    @discardableResult func send(_ item: Item) -> Bool {
        guard model?.requireSending() != false else { return false }
        guard !items.contains(where: { $0.id == item.id }) else { return false }
        var item = item
        if item.isText {
            // A new press must not inherit the protocol identity of a copied or edited item.
            item.sendID = Self.newID()
            item.textAttempted = false
            item.textTries = 0
            item.textNextTry = nil
            item.state = item.sendID == nil ? .failed : .waiting
            (item.request, item.saved, item.settled) = (nil, nil, nil)
        }
        queue(item)
        return true
    }

    private func queue(_ item: Item) {
        items.append(item)
        if !write() && item.isText { items[items.count - 1].state = .failed }
        Task { await pump() }
    }

    /// Persist every prepared file before the first upload starts, so no incomplete selection can commit.
    @discardableResult func sendFiles(_ selection: [Item]) -> Bool {
        guard model?.requireSending() != false else { return false }
        guard !selection.isEmpty, selection.allSatisfy({ $0.file != nil }) else { return false }
        let ids = Set(items.map(\.id))
        guard selection.allSatisfy({ !ids.contains($0.id) }) else { return false }
        items.append(contentsOf: selection)
        if !write() {
            for index in items.indices where selection.contains(where: { $0.id == items[index].id }) { items[index].state = .failed }
        }
        Task { await pump() }
        return true
    }

    func again(_ item: Item) {
        guard model?.requireSending() != false else { return }
        if againPhotoBatch(item) { return }
        guard let index = items.firstIndex(where: { $0.id == item.id }),
              items[index].state == .failed || items[index].state == .unsure else { return }
        var fresh = items.remove(at: index)
        (fresh.state, fresh.request, fresh.saved, fresh.part, fresh.at) = (.waiting, nil, nil, nil, Date())
        if fresh.isText {
            if !Self.validID(fresh.sendID) { fresh.sendID = Self.newID() }
            fresh.textAttempted = false
            fresh.textTries = 0
            fresh.textNextTry = nil
            fresh.settled = nil
            if fresh.sendID == nil { fresh.state = .failed }
        }
        queue(fresh)
    }

    func forget(_ item: Item) {
        if forgetPhotoBatch(item) { return }
        guard let index = items.firstIndex(where: { $0.id == item.id }) else { return }
        let item = items[index]
        if item.isText && (item.state == .waiting || item.state == .failed) {
            // Retire its permission to retry before removing the row. If the removal cannot be
            // written later, the saved row is terminal instead of a resurrected waiting send.
            items[index].state = .failed
            guard write() else {
                Toast.say("Couldn’t save this cancellation. The text may still be queued after reopening the app.")
                return
            }
        }
        if let request = item.request, item.state == .sending { Task { _ = try? await model?.ask("cancel_upload", ["request": request]) } }
        drop(item.id)
        write()
    }

    private func drop(_ id: UUID) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        let item = items.remove(at: index)
        photoHolds.remove(id)
        if let batch = item.file?.batch, !items.contains(where: { $0.thread == item.thread && $0.file?.batch?.id == batch.id }) {
            photoSettled.remove(PhotoKey(thread: item.thread, id: batch.id))
        }
        for path in [item.file?.path, item.file?.thumbnail].compactMap({ $0 }) where !items.contains(where: { $0.file?.path == path || $0.file?.thumbnail == path }) {
            try? FileManager.default.removeItem(atPath: path)
        }
    }

    /// Hands over what waits, oldest first in each chat. A refusal means nothing was sent, so it is tried again.
    func pump() async {
        guard pumping == nil else { return }
        giveUp()
        guard let model, model.sendingAllowed, model.session != nil, model.phase != "starting" else { return }
        let turn = UUID(), life = self.life
        pumping = turn
        defer { if pumping == turn { pumping = nil } }
        let session = model.session
        var held = Set<String>()
        for item in items where item.state == .waiting && !held.contains(item.thread) {
            // Taken back while the ones before it were handed over, or the connection is gone.
            guard self.life == life, self.model === model, model.session == session, model.sendingAllowed else { break }
            guard let before = items.firstIndex(where: { $0.id == item.id && $0 == item }) else { continue }
            if item.isText {
                guard Self.mayWait(item) else { items[before].state = .failed; keep(); continue }
                if model.phase != "live" || (item.textNextTry ?? .distantPast) > Date() { held.insert(item.thread); continue }
                // Save the intent before Rust can accept anything. A crash from here on is uncertain.
                items[before].state = .sending
                items[before].textAttempted = true
                guard write() else { items[before].state = .failed; held.insert(item.thread); continue }
            } else if item.file != nil {
                // A restart during the bridge call must say unsure, including for encrypted batch members.
                items[before].state = .sending
                guard write() else { items[before].state = .failed; held.insert(item.thread); continue }
            }
            let handed = items[before]
            let result: Result<Row, Error>
            if let batch = item.file?.batch, batch.joined { photoHanding[item.id] = PhotoKey(thread: item.thread, id: batch.id) }
            do { result = .success(try await hand(item, to: model)) } catch { result = .failure(error) }
            guard self.life == life, self.model === model else { break }
            photoHanding[item.id] = nil
            guard let index = items.firstIndex(where: { $0.id == item.id }) else {
                if case .success(let answer) = result, let request = answer["request"] as? Int, model.session == session {
                    if let batch = item.file?.batch, batch.joined {
                        let key = PhotoKey(thread: item.thread, id: batch.id)
                        photoAborted.insert(key)
                        photoDropped[request] = (key, true)
                    }
                    _ = try? await model.ask("cancel_upload", ["request": request])
                }
                continue
            }
            // A disconnect or an explicit retry while the answer was pending owns the newer state.
            guard items[index] == handed else { continue }
            switch result {
            case .success(let answer):
                items[index].request = answer["request"] as? Int
                // Of a session that ended, no news will come.
                items[index].state = model.session == session && (items[index].request ?? 0) > 0 ? .sending : .unsure
                keep()
            case .failure(let error):
                held.insert(item.thread)
                let code = (error as? Engine.Refused)?.code ?? ""
                if item.isText {
                    // Only these refusals establish that Rust never accepted a send. An unreadable
                    // answer or a cancelled account transition may already have sent the text.
                    if ["refused", "no_session", "read", "sending_off"].contains(code) {
                        waitText(index, counting: code != "no_session" && code != "sending_off" && model.sendingAllowed && model.phase == "live")
                    } else {
                        items[index].state = ["read_only", "send_id", "question"].contains(code) ? .failed : .unsure
                    }
                    if !keep() && items[index].state == .waiting { items[index].state = .failed }
                } else if item.file != nil {
                    if ["refused", "no_session", "read", "sending_off"].contains(code) { items[index].state = .waiting }
                    else {
                        let notSent = ["file", "too_large", "path", "thread", "read_only", "no_account", "not_sent", "unknown_message", "thread_changed"]
                        items[index].state = notSent.contains(code) ? .failed : .unsure
                    }
                } else if !["refused", "no_session", "read_only", "read", "sending_off"].contains(code) { items[index].state = .failed }
            }
        }
        if self.life == life { await settlePhotoBatches(); giveUp() }
    }

    /// After a while without being taken, it is the person's turn.
    private func giveUp() {
        for index in items.indices where items[index].state == .waiting && items[index].isText && !Self.mayWait(items[index]) { items[index].state = .failed }
        // A long upload before it is no reason to give up.
        guard !items.contains(where: { $0.state == .sending }) else { keep(); return }
        for index in items.indices where items[index].state == .waiting && !items[index].isText && items[index].at < Date().addingTimeInterval(-90) { items[index].state = .failed }
        keep()
    }

    private func hand(_ item: Item, to model: Model) async throws -> Row {
        guard model.sendingAllowed else { throw Engine.Refused(code: "sending_off") }
        if let file = item.file {
            // Match Android SendQueue: a held upload no longer occupies one of the three slots.
            if file.batch != nil && items.filter({ $0.id != item.id && $0.file != nil && $0.state == .sending && !photoHolds.contains($0.id) }).count >= 3 { throw Engine.Refused(code: "refused") }
            var fields: Row = ["path": file.path, "name": file.name, "mime": file.mime, "caption": file.caption, "width": file.width, "height": file.height]
            if let thumbnail = file.thumbnail { fields["thumbnail"] = thumbnail }
            fields["shape"] = file.shape
            for (key, on) in [("voice", file.voice), ("gif", file.gif), ("sticker", file.sticker), ("once", file.once)] { fields[key] = on }
            fields["reply"] = item.reply
            if let batch = file.batch { fields["set"] = batch.fields }
            let answer = try await model.ask("file", ["file": fields], in: item.thread, slow: true)
            guard let request = answer["request"] as? Int, request > 0 else { throw UnknownFileHandover() }
            return answer
        }
        if let sticker = item.sticker { return try await model.ask("listed_sticker", ["sticker": sticker, "reply": item.reply], in: item.thread, slow: true) }
        if let copied = item.copied, copied.count == 2 {
            return try await model.ask("copy_sticker", ["source": copied[0], "message": copied[1], "reply": item.reply], in: item.thread, slow: true)
        }
        if let place = item.place, place.count == 2 { return try await model.ask("location", ["latitude": place[0], "longitude": place[1], "reply": item.reply], in: item.thread) }
        if item.size > 0 { return try await model.ask("large_emoji", ["emoji": item.text, "size": item.size, "send_id": item.sendID], in: item.thread) }
        let card = item.link.flatMap { $0.fits(item.text, mentions: !item.mentions.isEmpty) ? $0 : nil }
        var picture: URL?
        if let thumbnail = card?.thumbnail, thumbnail.valid, let file = place("jpg"),
           (try? thumbnail.jpeg.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])) != nil { picture = file }
        // Rust reads this JPEG before accepting the request. The durable copy stays in the item.
        defer { if let picture { try? FileManager.default.removeItem(at: picture) } }
        var fields = LinkDraft.textFields(item.text, reply: item.reply,
            mentions: item.mentions.map { ["person": $0.person, "at": $0.at, "length": $0.length] as Row },
            card: card, picture: picture?.path)
        fields["send_id"] = item.sendID
        return try await model.ask("text", fields, in: item.thread, slow: card != nil)
    }

    // MARK: Changing a message

    /// Asks for a change of one message. Says `failed` when it did not happen.
    @discardableResult
    func act(_ what: String, _ fields: [String: Any?], message: String, in thread: String, failed: String) async -> Bool {
        guard model?.requireSending() != false else { return false }
        let session = model?.session
        guard let model, let request = (try? await model.ask(what, fields, in: thread))?["request"] as? Int, model.session == session else { Toast.say(failed); return false }
        acts[request] = (message, failed)
        return true
    }

    /// Chooses a reaction, or takes the same one back.
    func react(_ emoji: String, to message: Message) {
        guard model?.requireSending() != false else { return }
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
        forwarding.lost()
        clearPhotoBatches()
        for index in items.indices where items[index].state == .sending { (items[index].state, items[index].part) = (.unsure, nil) }
        keep()
        acts = [:]
        reactions = [:]
    }

    func settle(_ sends: [Row]) async {
        let life = self.life
        forwarding.settle(sends)
        for item in items where item.state == .sent && (item.settled ?? .distantPast) < Date().addingTimeInterval(-8) { drop(item.id) }
        guard busy || items.contains(where: { $0.state == .sent }) else { return }
        for row in sends {
            guard let request = row["request"] as? Int else { continue }
            let state = row.text("state"), index = items.firstIndex { $0.request == request && $0.state == .sending }
            if let dropped = photoDropped[request], ["held", "confirmed", "unconfirmed", "failed", "rejected", "not_sent", "cancelled"].contains(state) {
                photoDropped[request] = (dropped.key, false)
            }
            if state == "held", let index, items[index].file?.batch?.joined == true {
                photoHolds.insert(items[index].id)
                items[index].part = 1
            }
            switch state {
            case "confirmed":
                if let index { (items[index].state, items[index].settled, items[index].part) = (.sent, Date(), nil) }
                acts[request] = nil
            case "unconfirmed":
                if let index { (items[index].state, items[index].part) = (.unsure, nil) }
                if acts.removeValue(forKey: request) != nil { Toast.say("Messenger has not confirmed this. It may or may not have happened.") }
            case "failed", "rejected", "not_sent", "cancelled":
                if let index {
                    if items[index].isText && Self.textNeverSent(state, row.text("reason")) {
                        waitText(index, counting: model?.sendingAllowed == true && model?.phase == "live")
                    } else {
                        let uncertain = items[index].isText && state == "failed" && ["unconfirmed", "session_ended"].contains(row.text("reason"))
                        (items[index].state, items[index].part) = (uncertain ? .unsure : .failed, nil)
                    }
                }
                if let act = acts.removeValue(forKey: request) { reactions[act.message] = nil; Toast.say(act.failed) }
            default: break
            }
        }
        await settlePhotoBatches()
        guard self.life == life else { return }
        keep()
        guard let model else { return }
        let session = model.session
        let asked = items.filter { $0.request != nil && $0.saved == nil && ($0.state == .sending || $0.state == .sent) }.compactMap(\.request)
        if !asked.isEmpty, let found = (try? await model.ask("saved_as", ["requests": asked]))?.row("saved") {
            guard self.life == life, self.model === model, model.session == session else { return }
            for index in items.indices { if let request = items[index].request, let id = found["\(request)"] as? String { items[index].saved = id } }
            keep()
        }
        for item in items where item.state == .sending && item.file != nil {
            if photoHolds.contains(item.id) { continue }
            guard let request = item.request, let progress = try? await model.ask("upload_progress", ["request": request]),
                  let index = items.firstIndex(where: { $0.id == item.id }) else { continue }
            let total = progress.number("total")
            let part = total > 0 ? Double(progress.number("done")) / Double(total) : nil
            if items[index].part != part { items[index].part = part }
        }
    }
    // MARK: Photo batches

    private func clearPhotoBatches() {
        photoHolds = []; photoSettled = []; photoAborted = []; photoDropped = [:]; photoHanding = [:]
    }

    /// One retry retries the failed members in picked order, retaining every caption and reply snapshot.
    private func againPhotoBatch(_ item: Item) -> Bool {
        guard let current = items.first(where: { $0.id == item.id }), let batch = current.file?.batch else { return false }
        guard current.state == .failed || current.state == .unsure else { return true }
        let members = items.filter { $0.thread == current.thread && $0.file?.batch?.id == batch.id }
        if batch.joined && members.contains(where: { $0.state == .waiting || $0.state == .sending }) { return true }
        let retry = members.filter { $0.state == .failed || $0.state == .unsure }
            .sorted { ($0.file?.batch?.index ?? 0) < ($1.file?.batch?.index ?? 0) }
        let next = UUID().uuidString
        let ids = Set(retry.map(\.id))
        items.removeAll { ids.contains($0.id) }
        if batch.joined && !items.contains(where: { $0.thread == current.thread && $0.file?.batch?.id == batch.id }) {
            photoSettled.remove(PhotoKey(thread: current.thread, id: batch.id))
        }
        for (index, var fresh) in retry.enumerated() {
            photoHolds.remove(fresh.id)
            (fresh.state, fresh.request, fresh.saved, fresh.part, fresh.settled, fresh.at) = (.waiting, nil, nil, nil, nil, Date())
            if batch.joined {
                // A fresh attempt cannot pick up a late upload or abort from the previous one.
                fresh.file?.batch = retry.count > 1 ? OutFile.Batch(id: next, size: retry.count, index: index, joined: true) : nil
            }
            items.append(fresh)
        }
        write()
        Task { await pump() }
        return true
    }

    /// An unsubmitted or terminal member can be removed alone. Cancelling an accepted joined message
    /// gives back all its uploads: a held part can no longer be removed through cancel_upload.
    private func forgetPhotoBatch(_ item: Item) -> Bool {
        guard let current = items.first(where: { $0.id == item.id }), let batch = current.file?.batch, batch.joined else { return false }
        let key = PhotoKey(thread: current.thread, id: batch.id)
        if current.state != .sending && photoHanding[current.id] == nil {
            drop(current.id)
            write()
            Task { await settlePhotoBatches() }
            return true
        }
        let members = items.filter { $0.thread == current.thread && $0.file?.batch?.id == batch.id }
        let abort = !photoSettled.contains(key)
        if abort { photoAborted.insert(key) }
        var requests: [Int] = []
        for member in members {
            if abort, let request = member.request, member.state == .sending {
                photoDropped[request] = (key, !photoHolds.contains(member.id))
                if !photoHolds.contains(member.id) { requests.append(request) }
            }
            drop(member.id)
        }
        write()
        let life = self.life, model = self.model, session = self.model?.session
        Task {
            for request in requests {
                guard self.life == life, model?.session == session else { return }
                _ = try? await model?.ask("cancel_upload", ["request": request])
            }
            guard self.life == life else { return }
            await settlePhotoBatches()
        }
        return true
    }

    /// Rust holds plain uploads until all surviving members finish. One failure gives the whole set back.
    private func settlePhotoBatches() async {
        guard let model, let session = model.session else { return }
        let life = self.life
        let grouped = Dictionary(grouping: items.filter { $0.file?.batch?.joined == true }) {
            PhotoKey(thread: $0.thread, id: $0.file!.batch!.id)
        }
        for key in Set(grouped.keys).union(photoAborted) {
            guard !photoSettled.contains(key), !photoHanding.values.contains(key),
                  !photoDropped.values.contains(where: { $0.key == key && $0.moving }) else { continue }
            let members = grouped[key] ?? []
            guard !members.contains(where: { $0.state == .waiting || $0.state == .sending && !photoHolds.contains($0.id) }) else { continue }
            guard photoAborted.contains(key) || members.contains(where: { $0.state == .sending || $0.state == .failed }) else { continue }
            let send = !photoAborted.contains(key) && !members.isEmpty && members.allSatisfy { $0.state == .sending && photoHolds.contains($0.id) }
            // Held parts may be cleaned up while off, but a completed set cannot be committed.
            guard !send || model.sendingAllowed else { continue }
            // Reserve before suspending so a concurrent status tick cannot issue a competing settlement.
            photoSettled.insert(key)
            do { _ = try await model.ask("settle_set", ["set": key.id, "send": send]) } catch {
                if self.life == life && model.session == session { photoSettled.remove(key) }
                continue
            }
            guard self.life == life, self.model === model, model.session == session else { return }
            if !send {
                for index in items.indices where items[index].thread == key.thread && items[index].file?.batch?.id == key.id && items[index].state == .sending {
                    (items[index].state, items[index].part) = (.failed, nil)
                    photoHolds.remove(items[index].id)
                }
            }
            photoAborted.remove(key)
            photoDropped = photoDropped.filter { $0.value.key != key }
        }
        keep()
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
