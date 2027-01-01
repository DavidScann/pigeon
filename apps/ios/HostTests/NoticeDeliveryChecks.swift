import Foundation

// In-memory stand-ins for local notification APIs. The runner compiles production Notices.swift
// with Apple imports removed and lifecycle observers delivered directly on the calling MainActor.
// This is not an Apple SDK check.
struct UNNotificationPresentationOptions: OptionSet { let rawValue: Int; static let banner = Self(rawValue: 1), sound = Self(rawValue: 2) }
struct UNAuthorizationOptions: OptionSet { let rawValue: Int; static let alert = Self(rawValue: 1), sound = Self(rawValue: 2), badge = Self(rawValue: 4) }
struct UNNotificationActionOptions: OptionSet { let rawValue: Int; static let authenticationRequired = Self(rawValue: 1) }
class UNNotificationAction { init(identifier: String, title: String, options: UNNotificationActionOptions) {} }
final class UNTextInputNotificationAction: UNNotificationAction {
    init(identifier: String, title: String, options: UNNotificationActionOptions, textInputButtonTitle: String, textInputPlaceholder: String) { super.init(identifier: identifier, title: title, options: options) }
}
final class UNNotificationCategory: NSObject {
    let identifier: String, actions: [UNNotificationAction]
    init(identifier: String, actions: [UNNotificationAction], intentIdentifiers: [String]) { self.identifier = identifier; self.actions = actions }
}
struct UNNotificationSound { static let `default` = Self() }
class UNNotificationContent {
    var title = "", subtitle = "", body = "", threadIdentifier = "", categoryIdentifier = "", summaryArgument = ""
    var userInfo: [AnyHashable: Any] = [:], attachments: [String] = []
    var sound: UNNotificationSound?
    func mutableCopy() -> Any {
        let next = UNMutableNotificationContent()
        next.title = title; next.subtitle = subtitle; next.body = body; next.threadIdentifier = threadIdentifier
        next.categoryIdentifier = categoryIdentifier; next.summaryArgument = summaryArgument; next.userInfo = userInfo
        next.attachments = attachments; next.sound = sound
        return next
    }
}
final class UNMutableNotificationContent: UNNotificationContent {}
class UNNotificationTrigger {}
final class UNTimeIntervalNotificationTrigger: UNNotificationTrigger {
    let due: Date
    init(timeInterval: TimeInterval, repeats: Bool) { due = Date(timeIntervalSinceNow: timeInterval) }
    func nextTriggerDate() -> Date? { due }
}
struct UNNotificationRequest { let identifier: String, content: UNNotificationContent, trigger: UNNotificationTrigger? }
struct UNNotification { let request: UNNotificationRequest }
class UNNotificationResponse {
    let notification: UNNotification, actionIdentifier: String
    init(_ request: UNNotificationRequest, action: String) { notification = UNNotification(request: request); actionIdentifier = action }
}
final class UNTextInputNotificationResponse: UNNotificationResponse {
    let userText: String
    init(_ request: UNNotificationRequest, text: String) { userText = text; super.init(request, action: "reply") }
}
let UNNotificationDefaultActionIdentifier = "default"
protocol UNUserNotificationCenterDelegate: AnyObject {
    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void)
    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void)
}
@MainActor final class UNUserNotificationCenter {
    static let shared = UNUserNotificationCenter()
    static func current() -> UNUserNotificationCenter { shared }
    weak var delegate: UNUserNotificationCenterDelegate?
    var delivered: [UNNotification] = [], pending: [UNNotificationRequest] = [], categories = Set<UNNotificationCategory>()
    var beforeAdd: ((UNNotificationRequest) -> Void)?, beforeAuthorization: (() -> Void)?
    func requestAuthorization(options: UNAuthorizationOptions) async throws -> Bool { beforeAuthorization?(); return true }
    func deliveredNotifications() async -> [UNNotification] { delivered }
    func pendingNotificationRequests() async -> [UNNotificationRequest] { pending }
    func add(_ request: UNNotificationRequest) async throws {
        beforeAdd?(request)
        let copy = UNNotificationRequest(identifier: request.identifier, content: request.content.mutableCopy() as! UNMutableNotificationContent, trigger: request.trigger)
        if request.trigger == nil { delivered.removeAll { $0.request.identifier == request.identifier }; delivered.append(UNNotification(request: copy)) }
        else { pending.removeAll { $0.identifier == request.identifier }; pending.append(copy) }
    }
    func setNotificationCategories(_ categories: Set<UNNotificationCategory>) { self.categories = categories }
    func removeAllDeliveredNotifications() { delivered = [] }
    func removeAllPendingNotificationRequests() { pending = [] }
    func removeDeliveredNotifications(withIdentifiers ids: [String]) { delivered.removeAll { ids.contains($0.request.identifier) } }
    func removePendingNotificationRequests(withIdentifiers ids: [String]) { pending.removeAll { ids.contains($0.identifier) } }
    func setBadgeCount(_ count: Int, withCompletionHandler done: @escaping (Error?) -> Void) { done(nil) }
    func setBadgeCount(_ count: Int) async throws {}
}
@MainActor final class UIApplication {
    enum State { case active, inactive, background }
    static let shared = UIApplication()
    var applicationState = State.active, isProtectedDataAvailable = true
    static let willResignActiveNotification = Notification.Name("notice-will-resign"), didEnterBackgroundNotification = Notification.Name("notice-background")
    static let didBecomeActiveNotification = Notification.Name("notice-active")
    static let protectedDataWillBecomeUnavailableNotification = Notification.Name("notice-protected"), protectedDataDidBecomeAvailableNotification = Notification.Name("notice-unprotected")
}
final class BGAppRefreshTaskRequest { var earliestBeginDate: Date?; init(identifier: String) {} }
final class BGTaskScheduler { static let shared = BGTaskScheduler(); func submit(_ request: BGAppRefreshTaskRequest) throws {} }
enum NoticeTestPrivacy {
    static let domain = "pigeon-notice-privacy-" + UUID().uuidString
    static let defaults = UserDefaults(suiteName: domain)!
    static func previews(_ enabled: Bool, account: String = "111") {
        AccountPrivacy.setPreviews(enabled, account: account, defaults: defaults)
    }
}

enum Choice {
    static let notices = "host_notices", previews = "host_previews", lock = "host_lock", savePhotos = "host_save_photos"
    static var values: [String: Bool] = [:]
    static func on(_ key: String, or value: Bool = false) -> Bool { values[key] ?? value }
    static var start: UInt64?
    static var photoSaveStart: UInt64? { on(savePhotos) ? start : nil }
    static func chooseSavePhotos(_ enabled: Bool) { if enabled { start = AutoSave.milliseconds() }; values[savePhotos] = enabled }
}
// Automatic exports have their own production-code host suite in AutoSaveTests.sh.
@MainActor final class NoticeTestMedia { func autoSaveAllowed(_ message: Message, since: UInt64) async -> Bool { false } }
typealias Row = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func rows(_ key: String) -> [Row] { self[key] as? [Row] ?? [] }
}
enum Kind: String { case text = "Text", image = "Image", other = "Other"; var words: String { self == .image ? "Photo" : "Attachment" } }
struct Message {
    let id: String, thread: String, short: String
    init(_ row: Row, me: String) { id = row.text("id"); thread = row.text("thread"); short = row.text("body") }
}
@MainActor final class NoticeTestKeep {
    struct Saved { var toldUntil: Double?; var noticeSince: UInt64?; var noticeRow: UInt64?; var photoSaves: AutoSave.Queue? }
    var saved = Saved(), mutedThreads = Set<String>(), mentionThreads = Set<String>()
    var writes: [Saved] = []
    func change(_ edit: (inout Saved) -> Void) { edit(&saved) }
    func write() { writes.append(saved) }
    func muted(_ thread: String) -> Bool { mutedThreads.contains(thread) }
    func mentionsWhenMuted(_ thread: String) -> Bool { mentionThreads.contains(thread) }
}
struct NoticeTestChat { let id: String, name: String; let unread: Bool, muted: Bool, group: Bool }
struct NoticeTestInfo { var timer = 0, held = false }
@MainActor final class Model {
    static let shared = Model()
    private init() {
        // Simulate an iOS defaults write during singleton initialization. The privacy observer
        // must be installed only after this initializer has finished.
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: nil)
    }
    var sendingAllowed = true
    var account: String? = "111", accountGeneration = 0, demo = false, opening = false, hidden = false, online = true, sparing = false
    var keep = NoticeTestKeep(), chats: [NoticeTestChat] = []
    var media = NoticeTestMedia(), answers = 0, opens = 0
    var incomingFails = false
    var query: (String, [String: Any?]) -> Row = { _, _ in [:] }
    func isCurrentAccount(_ generation: Int) -> Bool { generation == accountGeneration && account != nil }
    func shows(_ thread: String) -> Bool { false }
    func ask(_ what: String, _ fields: [String: Any?] = [:], in thread: String = "") async throws -> Row {
        if what == "incoming" && incomingFails { throw NoticeHostError.failed }
        return query(what, fields)
    }
    func answer(_ thread: String, _ text: String?, account: String?) async { answers += 1 }
    func show(thread: String, jump: String?, account expected: String) async { if expected == account { opens += 1 } }
    func info(_ thread: String) async -> NoticeTestInfo? { NoticeTestInfo() }
}
enum NoticeHostError: Error { case failed }
@MainActor enum Saving {
    static var attempts = 0, result = AutoSave.Result.retry
    static func save(_ message: Message, _ media: NoticeTestMedia, quiet: Bool, autoSave: AutoSaveGuard? = nil) async -> AutoSave.Result {
        attempts += 1; return result
    }
}
@MainActor enum Toast { static var last = ""; static func say(_ words: String) { last = words } }

@main struct NoticeDeliveryChecks {
    @MainActor private static var checks = 0
    @MainActor static func check(_ value: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1; precondition(value(), "NoticeDeliveryChecks:\(line): \(why)")
    }
    static func drain() async { for _ in 0..<30 { await Task.yield() } }
    @MainActor static func reset() async {
        let model = Model.shared, center = UNUserNotificationCenter.shared
        model.account = "111"; model.accountGeneration += 1; model.hidden = false; model.opens = 0; model.answers = 0
        model.keep = NoticeTestKeep(); model.keep.saved.noticeSince = 1; model.chats = []
        model.query = { _, _ in ["rows": [Row](), "active": [Row](), "head": 0, "standing": [Int]()] }
        UIApplication.shared.applicationState = .active
        UIApplication.shared.isProtectedDataAvailable = true
        Choice.values = [Choice.notices: true, Choice.lock: false]
        NoticeTestPrivacy.defaults.removePersistentDomain(forName: NoticeTestPrivacy.domain)
        NoticeTestPrivacy.previews(true)
        Choice.start = nil; model.sparing = false; model.incomingFails = false; Saving.attempts = 0; Saving.result = .retry
        center.beforeAdd = nil; center.beforeAuthorization = nil
        Notices.accountChanged(); Notices.privacyChanged()
        await drain()
    }
    @MainActor static func main() async {
        defer { NoticeTestPrivacy.defaults.removePersistentDomain(forName: NoticeTestPrivacy.domain) }
        Notices.ready()
        await reset()
        let model = Model.shared, center = UNUserNotificationCenter.shared
        let message = Message(["id": "m", "thread": "chat", "body": "private synthetic reminder"], me: "111")
        let due = Date(timeIntervalSinceNow: 600)
        await Notices.remind(message, in: "Private room", at: due)
        check(center.pending.count == 1 && center.pending[0].content.body.contains("private synthetic"), "unlocked reminder created")
        Choice.values[Choice.lock] = true; Notices.privacyChanged(); await drain()
        check(center.pending.count == 1 && center.pending[0].content.body == "Message reminder", "enabling app lock redacts the reminder without canceling it")
        check(abs((center.pending[0].trigger as? UNTimeIntervalNotificationTrigger)!.nextTriggerDate()!.timeIntervalSince(due)) < 1, "redaction preserves the original due date")
        Choice.values[Choice.notices] = false; Notices.privacyChanged(); await drain()
        check(center.pending.count == 1, "turning message alerts off keeps reminders")

        await reset()
        center.beforeAuthorization = { Choice.values[Choice.lock] = true; Notices.privacyChanged() }
        await Notices.remind(message, in: "Private room", at: due)
        await drain()
        check(center.pending.count == 1 && center.pending[0].content.body == "Message reminder", "authorization's privacy transition does not lose a reminder")

        await reset()
        center.beforeAdd = { _ in center.beforeAdd = nil; NoticeTestPrivacy.previews(false); Notices.privacyChanged() }
        await Notices.remind(message, in: "Private room", at: due)
        await drain()
        check(center.pending.count == 1 && center.pending[0].content.body == "Message reminder", "a privacy transition during add retries a safe reminder")
        check(abs((center.pending[0].trigger as? UNTimeIntervalNotificationTrigger)!.nextTriggerDate()!.timeIntervalSince(due)) < 1, "safe retry preserves the due date")

        await reset()
        await Notices.remind(message, in: "Private room", at: due)
        NoticeTestPrivacy.previews(false); Notices.privacyChanged(); Notices.muteChanged(); await drain()
        check(center.pending.count == 1 && center.pending[0].content.body == "Message reminder",
              "changing mute cannot cancel privacy cleanup that redacts an existing reminder")

        await reset()
        center.beforeAdd = { _ in center.beforeAdd = nil; model.account = "222"; model.accountGeneration += 1; Notices.accountChanged() }
        await Notices.unsent("chat")
        check(center.delivered.isEmpty && center.pending.isEmpty, "an add completing after an account switch is removed")

        await reset()
        let content = UNMutableNotificationContent()
        content.userInfo = ["account": "111", "thread": "chat", "message": "m", "notice": "message"]
        let request = UNNotificationRequest(identifier: "action", content: content, trigger: nil)
        model.sendingAllowed = false; Notices.privacyChanged(); await drain()
        center.delegate!.userNotificationCenter(center, didReceive: UNTextInputNotificationResponse(request, text: "must not send")) {}
        center.delegate!.userNotificationCenter(center, didReceive: UNNotificationResponse(request, action: "read")) {}
        await drain()
        check(model.answers == 0 && !Notices.mayAnswer(model), "turning off sending revokes actions on existing alerts")
        model.sendingAllowed = true; Notices.privacyChanged(); await drain()
        check(Notices.mayAnswer(model), "enabling sending restores quick actions when privacy allows")
        Choice.values[Choice.lock] = true; Notices.privacyChanged(); await drain()
        var done = false
        center.delegate!.userNotificationCenter(center, didReceive: UNTextInputNotificationResponse(request, text: "must not send")) { done = true }
        await drain()
        check(done && model.answers == 0, "an already delivered reply is blocked after app lock is enabled")
        Choice.values[Choice.lock] = false; NoticeTestPrivacy.previews(false); Notices.privacyChanged(); await drain()
        center.delegate!.userNotificationCenter(center, didReceive: UNNotificationResponse(request, action: "read")) {}
        await drain()
        check(model.answers == 0, "an old mark-read action cannot bypass previews off")
        NoticeTestPrivacy.previews(true); Notices.privacyChanged(); await drain()
        content.userInfo["account"] = "222"
        center.delegate!.userNotificationCenter(center, didReceive: UNTextInputNotificationResponse(request, text: "must not send")) {}
        await drain()
        check(model.answers == 0, "an inactive account cannot send")
        content.userInfo.removeValue(forKey: "account")
        center.delegate!.userNotificationCenter(center, didReceive: UNNotificationResponse(request, action: UNNotificationDefaultActionIdentifier)) {}
        await drain()
        check(model.opens == 0, "a legacy unscoped alert cannot open another account's chat")
        content.userInfo["account"] = "111"
        Choice.values[Choice.lock] = true; model.hidden = true; Notices.privacyChanged(); await drain()
        center.delegate!.userNotificationCenter(center, didReceive: UNNotificationResponse(request, action: UNNotificationDefaultActionIdentifier)) {}
        await drain()
        check(model.opens == 0, "a tap waits behind app lock")
        model.hidden = false; Notices.privacyChanged(); await drain()
        check(model.opens == 1, "unlocking completes the same account's deferred navigation")

        await reset()
        let messageAt = UInt64(Date().timeIntervalSince1970 * 1_000) + 1_000
        var messageStage = 0
        model.query = { op, fields in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            let rows: [Row] = messageStage == 0 ? [["id": "new", "thread": "chat", "sender": "peer", "at": messageAt,
                "body": "synthetic private text", "sender_name": "Private friend", "title": "Private room"]] : []
            return ["rows": rows, "active": [Row](), "head": 9]
        }
        Choice.values[Choice.lock] = true
        UIApplication.shared.applicationState = .background
        Notices.privacyChanged(); await drain()
        await Notices.check(model)
        check(center.delivered.count == 1 && center.delivered[0].request.content.body == "New message", "background message under app lock is generic")
        check(center.delivered[0].request.content.title == "Pigeon" && center.delivered[0].request.content.subtitle.isEmpty, "locked message reveals neither sender nor room")
        check(center.delivered[0].request.content.categoryIdentifier == "private-message", "locked message has no quick-action category")
        check(model.keep.saved.noticeRow == 9, "successful snapshot persists its arrival cursor")
        messageStage = 1; await Notices.check(model)
        check(center.delivered.isEmpty, "a removed or read message is withdrawn from delivered alerts")

        await reset()
        model.query = { op, fields in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            return ["rows": [["id": "muted", "thread": "chat", "sender": "peer", "at": messageAt, "body": "synthetic", "muted": true]],
                    "active": [Row](), "head": 10]
        }
        await Notices.check(model)
        check(center.delivered.isEmpty && model.keep.saved.noticeRow == 10, "a mute consumes the cursor without producing an alert")

        for (server, local) in [(true, false), (false, true), (true, true)] {
            for chosen in [false, true] {
                for targeted in [false, true] {
                    await reset()
                    if local { model.keep.mutedThreads.insert("chat") }
                    if chosen { model.keep.mentionThreads.insert("chat") }
                    let row: Row = ["id": "mention", "thread": "chat", "sender": "peer", "at": messageAt,
                        "body": "synthetic mention", "muted": server, "for_viewer": targeted]
                    var fresh = true
                    model.query = { op, _ in
                        if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
                        return ["rows": fresh ? [row] : [], "active": [row], "head": 12]
                    }
                    await Notices.check(model)
                    check(center.delivered.count == (chosen && targeted ? 1 : 0) && model.keep.saved.noticeRow == 12,
                          "server and device mute both require an explicit targeted-message exception")
                    fresh = false; model.keep.mentionThreads.remove("chat")
                    await Notices.check(model)
                    check(center.delivered.isEmpty, "active snapshot removes a delivered mention after revoking its exception")
                }
            }
        }

        await reset()
        model.keep.mentionThreads.insert("chat")
        model.query = { op, _ in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            return ["rows": [["id": "server-mention", "thread": "chat", "sender": "peer", "at": messageAt,
                "body": "synthetic", "muted": true, "for_viewer": true]], "active": [Row](), "head": 13]
        }
        await Notices.check(model)
        check(center.delivered.count == 1, "a server-only mute may deliver an explicitly allowed mention")
        model.keep.mentionThreads.remove("chat"); Notices.muteChanged(); await drain()
        check(center.delivered.isEmpty, "revoking the exception immediately withdraws a server-only muted alert")

        await reset()
        model.keep.mutedThreads.insert("chat"); model.keep.mentionThreads.insert("chat")
        model.query = { op, _ in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            return ["rows": [["id": "late-mention", "thread": "chat", "sender": "peer", "at": messageAt,
                "body": "synthetic", "for_viewer": true]], "active": [Row](), "head": 14]
        }
        center.beforeAdd = { _ in
            center.beforeAdd = nil; model.keep.mentionThreads.remove("chat"); Notices.muteChanged()
        }
        await Notices.check(model); await drain()
        check(center.delivered.isEmpty && model.keep.saved.noticeRow == 14, "a late add cannot revive a revoked mention exception")

        await reset()
        NoticeTestPrivacy.previews(false, account: "222")
        Choice.values[Choice.previews] = false
        var requestedPreviews: [Bool] = []
        model.query = { op, fields in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            requestedPreviews.append(fields["previews"] as? Bool == true)
            return ["rows": [["id": "account-preview", "thread": "chat", "sender": "peer", "at": messageAt,
                "body": "synthetic private text", "sender_name": "Private friend"]], "active": [Row](), "head": 15]
        }
        await Notices.check(model)
        check(center.delivered.count == 1 && center.delivered[0].request.content.body == "synthetic private text",
              "account preview opt-in is independent of legacy globals")
        model.account = "222"; model.accountGeneration += 1; model.keep = NoticeTestKeep(); model.keep.saved.noticeSince = 1
        Notices.accountChanged(); Notices.privacyChanged(); await drain()
        await Notices.check(model)
        check(center.delivered.count == 1 && center.delivered[0].request.content.body == "New message" &&
              center.delivered[0].request.content.title == "Pigeon", "switching uses the destination account preview refusal")
        check(requestedPreviews == [true, false] && !Notices.mayAnswer(model), "private account requests masked snapshots and has no quick actions")
        model.account = "111"; model.accountGeneration += 1; Notices.accountChanged(); Notices.privacyChanged(); await drain()
        check(Notices.mayAnswer(model), "switching back restores only that account explicit preview choice")

        await reset()
        model.query = { _, _ in
            model.account = "222"; model.accountGeneration += 1; model.keep = NoticeTestKeep(); Notices.accountChanged()
            return ["rows": [["id": "stale", "thread": "chat", "sender": "peer", "at": messageAt, "body": "synthetic"]],
                    "active": [Row](), "head": 11]
        }
        await Notices.check(model)
        check(center.delivered.isEmpty && model.keep.saved.noticeRow == nil, "a late snapshot cannot advance another account's cursor or post its contents")

        await reset()
        var stage = 0
        let now = UInt64(Date().timeIntervalSince1970 * 1_000)
        model.query = { op, fields in
            if op == "incoming" { return ["rows": [Row](), "active": [Row](), "head": 0] }
            let rows: [Row] = stage == 1 ? [["seq": 8, "at": now + 1_000, "message": "mine", "thread": "chat", "sender": "peer",
                "emoji": "❤️", "body": "Reacted ❤️ to your photo", "sender_name": "Synthetic friend", "title": "Synthetic room"]] : []
            return ["rows": rows, "head": stage == 0 ? 7 : 8, "standing": stage == 2 ? [] : [8]]
        }
        await Notices.check(model)
        check(center.delivered.isEmpty, "first reaction snapshot announces nothing")
        stage = 1; await Notices.check(model)
        check(center.delivered.count == 1 && center.delivered[0].request.content.body == "Reacted ❤️ to your photo", "fresh reaction uses Android wording")
        check(center.delivered[0].request.content.userInfo["account"] as? String == "111", "reaction payload has the owner")
        await Notices.check(model)
        check(center.delivered.count == 1, "the same reaction does not repeat")
        stage = 2; await Notices.check(model)
        check(center.delivered.isEmpty, "withdrawn reaction removes its delivered alert")

        await reset()
        let photoAt = AutoSave.milliseconds() + 1_000
        Choice.start = photoAt - 2_000; Choice.values[Choice.savePhotos] = true; Choice.values[Choice.notices] = false
        model.keep.saved.noticeRow = 40
        var photoStage = 0
        model.query = { op, _ in
            guard op == "incoming" else { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            let rows: [Row] = photoStage == 1 ? [] : [["id": "retry-photo", "thread": "photo-chat", "sender": "peer", "kind": "Image", "at": photoAt]]
            return ["rows": rows, "active": [Row](), "head": 41]
        }
        await Notices.check(model)
        check(model.keep.saved.noticeRow == 41 && model.keep.saved.photoSaves?.pending.map(\.id) == ["retry-photo"], "a failed automatic export survives consuming its notification row")
        check(model.keep.writes.first(where: { $0.photoSaves?.pending.isEmpty == false })?.noticeRow == 40, "the candidate write precedes the notice cursor write")
        check(Saving.attempts == 1 && center.delivered.isEmpty, "automatic exports remain independent of notification permission")
        photoStage = 1; Saving.result = .saved
        await Notices.check(model)
        check(Saving.attempts == 2 && model.keep.saved.photoSaves?.pending.isEmpty == true, "an empty later incoming snapshot retries an earlier candidate")
        check(model.keep.saved.photoSaves?.recent.map(\.id) == ["retry-photo"], "a successful retry is persisted for duplicate prevention")
        photoStage = 2; await Notices.check(model)
        check(Saving.attempts == 2, "a repeated snapshot of the successful ID never exports it twice")

        await reset()
        Choice.start = photoAt - 2_000; Choice.values[Choice.savePhotos] = true
        model.sparing = true
        model.query = { op, _ in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            return ["rows": [["id": "deferred-photo", "thread": "chat", "sender": "peer", "kind": "Image", "at": photoAt]], "active": [Row](), "head": 42]
        }
        await Notices.check(model)
        check(Saving.attempts == 0 && model.keep.saved.noticeRow == 42 && model.keep.saved.photoSaves?.pending.count == 1, "data saver can consume a notice cursor while retaining deferred IDs")
        model.incomingFails = true; model.sparing = false; Saving.result = .saved
        await Notices.check(model)
        check(Saving.attempts == 1 && model.keep.saved.photoSaves?.recent.map(\.id) == ["deferred-photo"], "an unrelated incoming read failure does not strand a queued export")

        model.sparing = true; model.incomingFails = false; Saving.result = .retry
        model.query = { op, _ in
            if op != "incoming" { return ["rows": [Row](), "head": 0, "standing": [Int]()] }
            return ["rows": [["id": "locked-photo", "thread": "chat", "sender": "peer", "kind": "Image", "at": photoAt]], "active": [Row](), "head": 43]
        }
        await Notices.check(model)
        check(model.keep.saved.photoSaves?.pending.count == 1, "lifecycle test has a queued export")
        NotificationCenter.default.post(name: UIApplication.protectedDataWillBecomeUnavailableNotification, object: nil)
        check(model.keep.saved.photoSaves?.pending.isEmpty == true, "device-lock notification immediately discards pending exports even before the UIKit flag changes")
        NotificationCenter.default.post(name: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil)
        model.sparing = false; await Notices.resumePhotoSaves(model)
        check(Saving.attempts == 1, "unlocking and restoring unrestricted data cannot revive discarded IDs")
        Choice.values[Choice.lock] = true; Notices.privacyChanged()
        var queued = AutoSave.Queue(account: "111", since: Choice.photoSaveStart!)
        queued.pending = [AutoSave.Photo(id: "lifecycle-photo", thread: "chat", at: photoAt)]
        model.keep.saved.photoSaves = queued
        NotificationCenter.default.post(name: UIApplication.willResignActiveNotification, object: nil)
        check(model.keep.saved.photoSaves?.pending.isEmpty == true && UIApplication.shared.applicationState == .active, "app-lock lifecycle invalidates a queue before UIApplication changes its state")
        NotificationCenter.default.post(name: UIApplication.didBecomeActiveNotification, object: nil)
        model.keep.saved.photoSaves = queued
        Notices.accountChanged()
        check(model.keep.saved.photoSaves?.pending.isEmpty == true, "account-change hook discards the departing account's pending identifiers synchronously")
        model.keep.saved.photoSaves = queued
        Choice.values[Choice.savePhotos] = false; Notices.privacyChanged()
        check(model.keep.saved.photoSaves?.pending.isEmpty == true, "opting out clears persisted pending identifiers before another refresh")
        print("NoticeDeliveryChecks: \(checks) checks passed")
    }
}
