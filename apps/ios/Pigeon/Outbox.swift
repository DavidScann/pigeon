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
        var isAction: Bool { file == nil && !isText }
    }

    weak var model: Model?
    /// Forward sheets track confirmations independently of ordinary text and photo batches.
    let forwarding = ForwardDelivery()
    @Published private(set) var items: [Item] = []
    /// Reactions just chosen, by message, until the saved row says the same. Empty takes one back.
    @Published private(set) var reactions: [String: String] = [:]
    @Published private(set) var pendingActions: [PendingAction] = []
    /// Supplied by Model from account-scoped routing facts, including send restrictions.
    var actionRoute: ((String) -> PendingAction.RouteStamp?)?
    var checkActionRoute: ((String) async -> PendingAction.Route?)?
    var actionOnline: ((PendingAction.Route) -> Bool)?
    /// Wall time, replaceable by synthetic tests. Pending actions expire even with sending off.
    var actionClock: () -> Date = Date.init
    var actionSleep: (TimeInterval) async throws -> Void = { seconds in
        try await Task.sleep(nanoseconds: UInt64(min(86_400, max(0, seconds)) * 1_000_000_000))
    }
    private var actionWakeup: Task<Void, Never>?
    private var actionWakeupAt: Date?
    private var actionWakeupToken = UUID()
    /// What to say when one of these requests fails.
    private struct ActionJob {
        let message, thread, failed: String
    }
    private var acts: [Int: ActionJob] = [:]
    private struct ActionCheck {
        let token: UUID, at: Date
        var task: Task<Void, Never>?
    }
    private var actionChecks: [UUID: ActionCheck] = [:]
    private var actionHanding: [UUID: PendingAction] = [:]
    /// A status tick can beat a suspended bridge answer. These receipts never authorize a replay.
    private var actionNews: [Int: Row] = [:]
    private var actionEpoch = UUID()
    private var queueOrders: [UUID: Int] = [:]
    private var queueSequence = 0
    private static let actionLimit = 50, sendLimit = 16
    private static let actionWait: TimeInterval = 24 * 60 * 60, actionCheckWait: TimeInterval = 5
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

    var busy: Bool { forwarding.busy || !pendingActions.isEmpty || !actionHanding.isEmpty || !acts.isEmpty || !photoAborted.isEmpty || items.contains { $0.state == .waiting || $0.state == .sending } }

    /// A preparing sheet must not enqueue into an outbox that has since closed or reopened.
    var fileContext: UUID { life }

    func items(_ thread: String) -> [Item] { items.filter { $0.thread == thread } }

    func open(_ account: URL) {
        forwarding.open(account)
        clearPhotoBatches()
        clearActions()
        (reactions, acts, queueOrders, queueSequence) = ([:], [:], [:], 0)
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
        for item in items { queueOrders[item.id] = nextOrder() }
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
        clearActions()
        life = UUID()
        pumping = nil
        (items, reactions, acts, written, folder) = ([], [:], [:], nil, nil)
        (queueOrders, queueSequence) = ([:], 0)
    }

    @discardableResult func write() -> Bool {
        // A pending sticker/location is an in-memory first dispatch, never restart permission.
        let transient = Set(pendingActions.compactMap(\.rowID))
        guard let folder, let data = try? JSONEncoder().encode(items.filter { !transient.contains($0.id) }) else { return false }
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
        if item.isAction {
            let accepted = enqueueActionItem(item)
            if !accepted { actionRefused(in: item.thread, failed: "Couldn’t queue this attachment.") }
            return accepted
        }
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
        queueOrders[item.id] = nextOrder()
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
        for item in selection { queueOrders[item.id] = nextOrder() }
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
        if items[index].isAction {
            var fresh = items[index]
            (fresh.state, fresh.request, fresh.saved, fresh.part, fresh.at) = (.waiting, nil, nil, nil, actionClock())
            if !enqueueActionItem(fresh, replacing: index) { actionRefused(in: fresh.thread, failed: "Couldn’t queue this attachment.") }
            return
        }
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
        if let action = pendingActions.first(where: { $0.rowID == item.id }) { cancelAction(action.id); return }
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
        if let request = item.request, item.state == .sending, !item.isAction { Task { _ = try? await model?.ask("cancel_upload", ["request": request]) } }
        drop(item.id)
        write()
    }

    private func drop(_ id: UUID) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        let item = items.remove(at: index)
        queueOrders[id] = nil
        photoHolds.remove(id)
        if let batch = item.file?.batch, !items.contains(where: { $0.thread == item.thread && $0.file?.batch?.id == batch.id }) {
            photoSettled.remove(PhotoKey(thread: item.thread, id: batch.id))
        }
        for path in [item.file?.path, item.file?.thumbnail].compactMap({ $0 }) where !items.contains(where: { $0.file?.path == path || $0.file?.thumbnail == path }) {
            try? FileManager.default.removeItem(atPath: path)
        }
    }

    /// Hands over durable messages, oldest first in each chat, alongside first-dispatch actions.
    func pump() async {
        pumpActions()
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
            if item.isAction || earlierAction(in: item.thread, than: queueOrders[item.id] ?? Int.max) || sendSlots >= Self.sendLimit {
                held.insert(item.thread)
                continue
            }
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
        if self.life == life { await settlePhotoBatches(); giveUp(); pumpActions() }
    }

    /// After a while without being taken, it is the person's turn.
    private func giveUp() {
        for index in items.indices where items[index].state == .waiting && items[index].isText && !Self.mayWait(items[index]) { items[index].state = .failed }
        // A long upload before it is no reason to give up.
        guard !items.contains(where: { $0.state == .sending }) else { keep(); return }
        for index in items.indices where items[index].state == .waiting && items[index].file != nil && items[index].at < Date().addingTimeInterval(-90) { items[index].state = .failed }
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

    func waitingActions(in thread: String) -> [PendingAction] { pendingActions.filter { $0.thread == thread } }

    /// A repeated tap on an outstanding change to this message is the same request.
    func changing(_ message: String, in thread: String) -> Bool {
        !message.isEmpty && (pendingActions.contains { $0.thread == thread && $0.message == message }
            || actionHanding.values.contains { $0.thread == thread && $0.message == message }
            || acts.values.contains { $0.thread == thread && $0.message == message })
    }

    var waitingCount: Int { pendingActions.count + items.filter { $0.state == .waiting && !$0.isAction }.count }

    func canQueueAction(in thread: String) -> Bool {
        model?.sendingAllowed == true && folder != nil && !thread.isEmpty && waitingCount < Self.actionLimit
            && actionRoute?(thread).map { $0.route != .unavailable } == true
            && checkActionRoute != nil && actionOnline != nil
    }

    /// Cancellation is possible only before handover, including while the route is being checked.
    @discardableResult func cancelAction(_ id: UUID) -> Bool {
        guard let action = pendingActions.first(where: { $0.id == id }) else { return false }
        pendingActions.removeAll { $0.id == id }
        actionChecks.removeValue(forKey: id)?.task?.cancel()
        if let row = action.rowID { drop(row) }
        clearReaction(action)
        keep()
        armActionExpiry()
        Task { await pump() }
        return true
    }

    private func nextOrder() -> Int { queueSequence += 1; return queueSequence }

    private var sendSlots: Int {
        acts.count + actionHanding.values.filter { action in
            !items.contains { $0.id == action.rowID && $0.state == .sending && !photoHolds.contains($0.id) }
        }.count
            + items.filter { $0.state == .sending && !photoHolds.contains($0.id) }.count
    }

    private func earlierAction(in thread: String, than order: Int) -> Bool {
        pendingActions.contains { $0.thread == thread && $0.order < order }
            || actionHanding.values.contains { $0.thread == thread && $0.order < order }
    }

    private func actionBlocked(_ action: PendingAction) -> Bool {
        actionHanding.values.contains { $0.thread == action.thread }
            || action.waited && acts.values.contains { $0.thread == action.thread }
            || items.contains { $0.id != action.rowID && $0.thread == action.thread &&
                ($0.state == .sending && action.waited || $0.state == .waiting && (queueOrders[$0.id] ?? 0) < action.order) }
    }

    private func clearActions() {
        actionWakeup?.cancel()
        actionWakeup = nil
        actionWakeupAt = nil
        actionWakeupToken = UUID()
        for check in actionChecks.values { check.task?.cancel() }
        actionChecks = [:]
        pendingActions = []
        actionHanding = [:]
        actionNews = [:]
        actionEpoch = UUID()
    }

    /// One bounded wakeup also expires queued actions when there is no session watcher.
    private func armActionExpiry() {
        let next = pendingActions.map { $0.at.addingTimeInterval(Self.actionWait) }.min()
        guard next != actionWakeupAt else { return }
        actionWakeup?.cancel()
        actionWakeup = nil
        actionWakeupAt = next
        let token = UUID(), life = self.life
        actionWakeupToken = token
        guard let next else { return }
        let delay = next.timeIntervalSince(actionClock()), sleep = actionSleep
        guard delay.isFinite else { return }
        actionWakeup = Task { [weak self] in
            guard !Task.isCancelled else { return }
            do { try await sleep(max(0, delay)) } catch { return }
            guard !Task.isCancelled, let self, self.life == life, self.actionWakeupToken == token else { return }
            self.actionWakeup = nil
            self.actionWakeupAt = nil
            await self.pump()
        }
    }

    private func actionRefused(in thread: String, failed: String) {
        if waitingCount >= Self.actionLimit { Toast.say("Not queued. There are already 50 outgoing messages and actions waiting.") }
        else if actionRoute?(thread) == nil { Toast.say("Couldn’t verify this conversation. Reopen it before trying again.") }
        else if actionRoute?(thread)?.route == .unavailable { Toast.say("Not queued. This conversation no longer allows this action.") }
        else { Toast.say(failed) }
    }

    private func clearReaction(_ action: PendingAction) {
        if case .reaction(let message, _) = action.payload { reactions[message] = nil }
    }

    private func enqueueActionItem(_ item: Item, replacing index: Int? = nil) -> Bool {
        let payload: PendingAction.Payload
        // A row represents exactly one action. Malformed payloads must never fall through to text.
        guard item.file == nil, [item.sticker != nil, item.copied != nil, item.place != nil].filter({ $0 }).count == 1 else { return false }
        if let sticker = item.sticker, sticker > 0 { payload = .sticker(sticker, reply: item.reply) }
        else if let copied = item.copied, copied.count == 2, copied.allSatisfy({ !$0.isEmpty }) {
            payload = .copiedSticker(source: copied[0], message: copied[1], reply: item.reply)
        } else if let place = item.place, place.count == 2, place.allSatisfy(\.isFinite),
                  (-90...90).contains(place[0]), (-180...180).contains(place[1]) {
            payload = .location(latitude: place[0], longitude: place[1], reply: item.reply)
        } else { return false }
        return enqueueAction(payload, in: item.thread, row: item, replacing: index, failed: "Couldn’t send this attachment.")
    }

    private func enqueueAction(_ payload: PendingAction.Payload, in thread: String, row: Item? = nil,
                               replacing index: Int? = nil, failed: String) -> Bool {
        guard canQueueAction(in: thread), !Task.isCancelled, let stamp = actionRoute?(thread) else { return false }
        let waited = model?.session == nil || actionOnline?(stamp.route) != true || sendSlots >= Self.sendLimit
            || pendingActions.contains { $0.thread == thread && $0.waited }
            || items.contains { $0.thread == thread && !$0.isAction && $0.state == .waiting }
        let action = PendingAction(id: UUID(), thread: thread, route: stamp.route, at: actionClock(),
                                   payload: payload, rowID: row?.id, failed: failed, order: nextOrder(), waited: waited)
        guard action.fits(stamp.route), action.at.timeIntervalSinceReferenceDate.isFinite,
              action.message.map({ !$0.isEmpty && !changing($0, in: thread) }) ?? true else { return false }
        pendingActions.append(action)
        if var row {
            (row.at, row.state, row.request, row.saved, row.settled, row.part) = (action.at, .waiting, nil, nil, nil, nil)
            queueOrders[row.id] = action.order
            if let index { items[index] = row } else { items.append(row) }
            keep()
        }
        armActionExpiry()
        Task { await pump() }
        return true
    }

    private func refuseAction(_ action: PendingAction, _ words: String) {
        guard pendingActions.contains(where: { $0.id == action.id }) else { return }
        pendingActions.removeAll { $0.id == action.id }
        actionChecks.removeValue(forKey: action.id)?.task?.cancel()
        if let row = action.rowID, let index = items.firstIndex(where: { $0.id == row }) { items[index].state = .failed }
        clearReaction(action)
        keep()
        armActionExpiry()
        Toast.say(words)
    }

    /// Read-only checks can suspend independently; a dead screen or stale lookup cannot hold the pump.
    private func pumpActions() {
        defer { armActionExpiry() }
        let now = actionClock()
        for action in pendingActions {
            let age = now.timeIntervalSince(action.at)
            if !age.isFinite || age < 0 || age >= Self.actionWait {
                refuseAction(action, "Not sent. The queued action expired.")
            } else if let check = actionChecks[action.id], now.timeIntervalSince(check.at) >= Self.actionCheckWait {
                actionChecks.removeValue(forKey: action.id)?.task?.cancel()
            }
        }
        for index in pendingActions.indices where model?.session == nil || actionOnline?(pendingActions[index].route) != true {
            pendingActions[index].waited = true
        }
        guard let model, model.sendingAllowed, let session = model.session, session > 0,
              let checkRoute = checkActionRoute else { return }
        let life = self.life, epoch = actionEpoch
        var held = Set<String>()
        for action in pendingActions {
            guard held.insert(action.thread).inserted else { continue }
            guard actionChecks[action.id] == nil, actionOnline?(action.route) == true,
                  sendSlots + actionChecks.count < Self.sendLimit else { continue }
            guard !actionBlocked(action) else { continue }
            guard let stamp = actionRoute?(action.thread) else { continue }
            guard stamp.route == action.route else {
                refuseAction(action, "Not sent. This conversation no longer allows this action.")
                continue
            }
            let token = UUID()
            actionChecks[action.id] = ActionCheck(token: token, at: now)
            let task = Task { [weak self, weak model] in
                guard !Task.isCancelled else { return }
                let route = await checkRoute(action.thread)
                guard let self, let model else { return }
                await self.checkedAction(action, route: route, stamp: stamp, token: token,
                                         model: model, session: session, life: life, epoch: epoch)
            }
            actionChecks[action.id]?.task = task
        }
    }

    private func checkedAction(_ checked: PendingAction, route: PendingAction.Route?, stamp: PendingAction.RouteStamp,
                               token: UUID, model: Model, session: Int, life: UUID, epoch: UUID) async {
        guard self.life == life, self.model === model, actionEpoch == epoch,
              let check = actionChecks[checked.id], check.token == token else { return }
        actionChecks[checked.id] = nil
        guard let action = pendingActions.first(where: { $0.id == checked.id }) else { return }
        let checkAge = actionClock().timeIntervalSince(check.at)
        guard checkAge.isFinite, checkAge >= 0, checkAge < Self.actionCheckWait else { return }
        let age = actionClock().timeIntervalSince(action.at)
        guard age.isFinite && age >= 0 && age < Self.actionWait else {
            refuseAction(action, "Not sent. The queued action expired."); return
        }
        guard !Task.isCancelled, model.sendingAllowed, model.session == session,
              actionRoute?(action.thread) == stamp else { return }
        guard let route else { return }
        guard route == action.route, action.fits(route) else {
            refuseAction(action, "Not sent. This conversation no longer allows this action."); return
        }
        guard actionOnline?(route) == true, sendSlots < Self.sendLimit, !actionBlocked(action) else { return }
        // Remove restart/automatic permission before any suspending bridge operation.
        pendingActions.removeAll { $0.id == action.id }
        armActionExpiry()
        actionHanding[action.id] = action
        if let row = action.rowID, let index = items.firstIndex(where: { $0.id == row }) {
            items[index].state = .sending
            guard write() else {
                items[index].state = .failed
                actionHanding[action.id] = nil
                Toast.say(action.failed)
                return
            }
        }
        let result: Result<Row, Error>
        do {
            result = .success(try await model.ask(action.operation, action.fields, in: action.thread,
                                                 slow: action.operation == "listed_sticker" || action.operation == "copy_sticker"))
        } catch { result = .failure(error) }
        guard self.life == life, self.model === model, actionEpoch == epoch,
              actionHanding.removeValue(forKey: action.id) != nil else { return }
        let index = action.rowID.flatMap { id in items.firstIndex(where: { $0.id == id }) }
        if case .success(let answer) = result, let request = answer["request"] as? Int, request > 0, model.session == session {
            if let index { (items[index].state, items[index].request) = (.sending, request) }
            else if action.rowID == nil {
                acts[request] = ActionJob(message: action.message ?? "", thread: action.thread, failed: action.failed)
            }
        } else {
            let code: String
            if case .failure(let error) = result { code = (error as? Engine.Refused)?.code ?? "" } else { code = "" }
            let neverAccepted = ["refused", "no_session", "read", "sending_off"].contains(code)
            if neverAccepted && (!model.sendingAllowed || model.session != session || actionOnline?(action.route) != true) {
                var waiting = action
                waiting.waited = true
                pendingActions.append(waiting)
                pendingActions.sort { $0.order < $1.order }
                armActionExpiry()
                if let index { (items[index].state, items[index].request) = (.waiting, nil) }
            } else {
                let failed = neverAccepted || ["thread", "read_only", "unknown_message", "not_your_message", "thread_changed", "not_sent", "none"].contains(code)
                if let index { items[index].state = failed ? .failed : .unsure }
                clearReaction(action)
                Toast.say(failed ? action.failed : "Messenger has not confirmed this. It may or may not have happened.")
            }
        }
        keep()
        if case .success(let answer) = result, let request = answer["request"] as? Int, let news = actionNews[request] {
            await settle([news])
        }
        if case .success(let answer) = result, (answer["request"] as? Int ?? 0) > 0 { Task { await pump() } }
    }

    /// Asks for a change of one message. Says `failed` when it did not happen.
    @discardableResult
    func act(_ what: String, _ fields: [String: Any?], message: String, in thread: String, failed: String) async -> Bool {
        guard model?.requireSending() != false else { return false }
        let payload: PendingAction.Payload?
        switch what {
        case "react":
            guard let emoji = fields["emoji"] as? String else { Toast.say(failed); return false }
            payload = .reaction(message: message, emoji: emoji)
        case "edit":
            guard let text = fields["text"] as? String, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { Toast.say(failed); return false }
            payload = .edit(message: message, text: text)
        case "unsend": payload = .unsend(message: message)
        case "bump": payload = .bump(message: message)
        default: payload = nil
        }
        if let payload {
            if changing(message, in: thread) { Toast.say("A change to this message is already waiting or sending."); return false }
            let accepted = enqueueAction(payload, in: thread, failed: failed)
            if !accepted { actionRefused(in: thread, failed: failed) }
            return accepted
        }
        let life = self.life, epoch = actionEpoch
        let session = model?.session
        guard let model, let request = (try? await model.ask(what, fields, in: thread))?["request"] as? Int, request > 0,
              self.life == life, self.model === model, actionEpoch == epoch, model.session == session else { Toast.say(failed); return false }
        acts[request] = ActionJob(message: message, thread: thread, failed: failed)
        return true
    }

    /// Chooses a reaction, or takes the same one back.
    func react(_ emoji: String, to message: Message) {
        guard model?.requireSending() != false else { return }
        guard !changing(message.id, in: message.thread) else { Toast.say("A change to this message is already waiting or sending."); return }
        let next = Emoji.same(emoji, mine(message)) ? "" : emoji
        if enqueueAction(.reaction(message: message.id, emoji: next), in: message.thread, failed: "Couldn’t react") { reactions[message.id] = next }
        else { actionRefused(in: message.thread, failed: "Couldn’t queue this reaction.") }
    }

    /// The account's own reaction as it looks now.
    func mine(_ message: Message) -> String { reactions[message.id] ?? message.mine ?? "" }

    /// The rows were read again: what they show need not be pretended any more.
    func read(_ rows: [Message]) {
        if items.contains(where: { $0.state == .sent && $0.saved != nil }) {
            let ids = Set(rows.map(\.id))
            for item in items where item.state == .sent && (item.saved.map(ids.contains) ?? false) { drop(item.id) }
        }
        keep()
        guard !reactions.isEmpty else { return }
        for row in rows { if let chosen = reactions[row.id], Emoji.same(chosen, row.mine ?? "") { reactions[row.id] = nil } }
    }

    // MARK: Settling

    /// The session ended, so nothing will hear of these any more.
    func lost() {
        let uncertainAction = !acts.isEmpty || !actionHanding.isEmpty
        forwarding.lost()
        clearPhotoBatches()
        for check in actionChecks.values { check.task?.cancel() }
        actionChecks = [:]
        actionHanding = [:]
        actionNews = [:]
        actionEpoch = UUID()
        for index in pendingActions.indices { pendingActions[index].waited = true }
        for index in items.indices where items[index].state == .sending { (items[index].state, items[index].part) = (.unsure, nil) }
        keep()
        acts = [:]
        reactions = [:]
        for action in pendingActions {
            if case .reaction(let message, let emoji) = action.payload { reactions[message] = emoji }
        }
        if uncertainAction { Toast.say("Messenger has not confirmed this. It may or may not have happened.") }
    }

    func settle(_ sends: [Row]) async {
        let life = self.life
        forwarding.settle(sends)
        for item in items where item.state == .sent && (item.settled ?? .distantPast) < Date().addingTimeInterval(-8) { drop(item.id) }
        guard busy || items.contains(where: { $0.state == .sent }) else { return }
        for row in sends {
            guard let request = row["request"] as? Int else { continue }
            let state = row.text("state"), index = items.firstIndex { $0.request == request && $0.state == .sending }
            if !actionHanding.isEmpty, ["confirmed", "unconfirmed", "failed", "rejected", "not_sent", "cancelled"].contains(state) {
                if actionNews.count >= 512 { actionNews = [:] }
                actionNews[request] = row
            }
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
                if let act = acts.removeValue(forKey: request) { reactions[act.message] = nil; Toast.say("Messenger has not confirmed this. It may or may not have happened.") }
            case "failed", "rejected", "not_sent", "cancelled":
                if let index {
                    if items[index].isText && Self.textNeverSent(state, row.text("reason")) {
                        waitText(index, counting: model?.sendingAllowed == true && model?.phase == "live")
                    } else {
                        let uncertain = items[index].isText && state == "failed" && ["unconfirmed", "session_ended"].contains(row.text("reason"))
                            || items[index].isAction && ForwardDelivery.State.outcome(row) == .unknown
                        (items[index].state, items[index].part) = (uncertain ? .unsure : .failed, nil)
                    }
                }
                if let act = acts.removeValue(forKey: request) {
                    reactions[act.message] = nil
                    Toast.say(ForwardDelivery.State.outcome(row) == .unknown
                        ? "Messenger has not confirmed this. It may or may not have happened." : act.failed)
                }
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
            queueOrders[fresh.id] = nextOrder()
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
