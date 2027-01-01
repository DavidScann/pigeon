import BackgroundTasks
import SwiftUI
import UserNotifications

/// Local alerts over the shared inbox snapshots. iOS decides when background refresh may run.
@MainActor enum Notices {
    static let task = "moe.saltcute.pigeon.refresh"
    private static let post = Post()
    private static var openedAt = Date()
    private static var lifetime = 0
    private static var accountLifetime = 0
    private static var checking: UUID?
    private static var reactions: NoticeReactions?
    private static var privacy: NoticePrivacy?
    private static var observers: [NSObjectProtocol] = []
    private static var pendingOpen: (owner: String, thread: String, message: String?)?

    private static var center: UNUserNotificationCenter { .current() }

    private static func policy(_ model: Model) -> NoticePrivacy {
        let lock = Choice.on(Choice.lock)
        return NoticePrivacy(enabled: Choice.on(Choice.notices), previews: AccountPrivacy.previews(model.account),
            lockEnabled: lock, locked: model.hidden || !UIApplication.shared.isProtectedDataAvailable || (lock && UIApplication.shared.applicationState != .active),
            sendingAllowed: model.sendingAllowed)
    }

    static func opened() {
        openedAt = Date()
        photoInactive = false
        center.removeAllDeliveredNotifications()
        privacyChanged()
    }

    static func ready() {
        center.delegate = post
        guard observers.isEmpty else { return }
        // Finish constructing Model.shared before observing defaults. A synchronous change
        // delivered from its initializer must never re-enter the singleton initializer.
        privacyChanged()
        for name in [UserDefaults.didChangeNotification, UIApplication.willResignActiveNotification, UIApplication.didBecomeActiveNotification,
                     UIApplication.didEnterBackgroundNotification, UIApplication.protectedDataWillBecomeUnavailableNotification,
                     UIApplication.protectedDataDidBecomeAvailableNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated {
                    if name == UIApplication.protectedDataWillBecomeUnavailableNotification { photoProtected = true }
                    if name == UIApplication.protectedDataDidBecomeAvailableNotification { photoProtected = false }
                    if name == UIApplication.willResignActiveNotification || name == UIApplication.didEnterBackgroundNotification { photoInactive = true }
                    if name == UIApplication.didBecomeActiveNotification { photoInactive = false }
                    privacyChanged()
                }
            })
        }
    }

    /// Call before the first await of an account switch or sign-out. No old work may post afterwards.
    static func accountChanged() {
        photosAccountChanged(Model.shared)
        lifetime &+= 1
        accountLifetime &+= 1
        checking = nil
        reactions = nil
        pendingOpen = nil
        privacy = nil
        center.removeAllPendingNotificationRequests()
        center.removeAllDeliveredNotifications()
        center.setBadgeCount(0) { _ in }
    }

    /// Call when the app lock changes. Defaults and background transitions also arrive here.
    static func privacyChanged() {
        let model = Model.shared, next = policy(Model.shared)
        photoPrivacyChanged(model)
        if next != privacy {
            privacy = next
            lifetime &+= 1
            checking = nil
            if !next.content || !next.enabled { reactions = nil }
            let reply = UNTextInputNotificationAction(identifier: "reply", title: "Reply", options: .authenticationRequired, textInputButtonTitle: "Send", textInputPlaceholder: "Message")
            let read = UNNotificationAction(identifier: "read", title: "Mark as read", options: .authenticationRequired)
            center.setNotificationCategories([
                UNNotificationCategory(identifier: "message", actions: next.actions ? [reply, read] : [], intentIdentifiers: []),
                UNNotificationCategory(identifier: "private-message", actions: [], intentIdentifiers: []),
                UNNotificationCategory(identifier: "reaction", actions: [], intentIdentifiers: []),
                UNNotificationCategory(identifier: "reminder", actions: [], intentIdentifiers: []),
            ])
            let stamp = lifetime, accountStamp = accountLifetime, generation = model.accountGeneration, owner = model.account
            Task {
                @MainActor func sameAccount() -> Bool { accountStamp == accountLifetime && (owner == nil || (model.account == owner && model.isCurrentAccount(generation))) }
                @MainActor func current() -> Bool { stamp == lifetime && sameAccount() }
                let delivered = await center.deliveredNotifications()
                guard current() else { return }
                let remove = delivered.compactMap { notice -> String? in
                    let info = notice.request.content.userInfo, kind = info["notice"] as? String
                    let unscoped = info["account"] == nil || (owner != nil && info["account"] as? String != owner)
                    let unsafe = !next.content || (!next.actions && notice.request.content.categoryIdentifier == "message")
                    let disabled = !next.enabled && kind != "reminder"
                    return unscoped || unsafe || disabled ? notice.request.identifier : nil
                }
                center.removeDeliveredNotifications(withIdentifiers: remove)
                let requests = await center.pendingNotificationRequests()
                guard current() else { return }
                for request in requests {
                    guard current() else { return }
                    let info = request.content.userInfo
                    let reminder = info["notice"] as? String == "reminder" || request.identifier.hasPrefix("remind-")
                    let unscoped = info["account"] == nil
                    if !unscoped && owner != nil && info["account"] as? String != owner {
                        center.removePendingNotificationRequests(withIdentifiers: [request.identifier])
                    } else if reminder {
                        // Keep the due date. Reusing a time-interval trigger would start its whole delay again.
                        let due = (info["remind_at"] as? Double).map { Date(timeIntervalSince1970: $0) } ?? (request.trigger as? UNTimeIntervalNotificationTrigger)?.nextTriggerDate()
                        if (!next.reminderContent || unscoped), request.content.body != "Message reminder",
                           let due, due > Date(),
                           let content = request.content.mutableCopy() as? UNMutableNotificationContent {
                            content.title = "Pigeon"; content.subtitle = ""; content.body = "Message reminder"
                            content.categoryIdentifier = "reminder"; content.attachments = []
                            let trigger = UNTimeIntervalNotificationTrigger(timeInterval: max(1, due.timeIntervalSinceNow), repeats: false)
                            // Generic content stays safe through another privacy transition.
                            _ = await add(UNNotificationRequest(identifier: request.identifier, content: content, trigger: trigger), valid: sameAccount)
                            guard current() else { return }
                        }
                    } else if unscoped || !next.enabled || !next.content || (!next.actions && request.content.categoryIdentifier == "message") {
                        center.removePendingNotificationRequests(withIdentifiers: [request.identifier])
                    }
                }
                if !next.enabled { try? await center.setBadgeCount(0) }
            }
        }
        openWhenUnlocked(model)
    }

    /// Also used by the reply path after its own connection awaits.
    static func mayAnswer(_ model: Model) -> Bool { policy(model).actions && !model.demo }

    /// A revoked exception invalidates an in-flight add as well as already delivered alerts.
    static func muteChanged() {
        // Reschedule any privacy cleanup this generation invalidates, including reminder
        // redaction already queued by a simultaneous previews or app-lock change.
        privacy = nil
        privacyChanged()
        let model = Model.shared, owner = Model.shared.account, generation = Model.shared.accountGeneration, stamp = lifetime
        Task {
            let delivered = await center.deliveredNotifications()
            guard stamp == lifetime, model.account == owner, model.isCurrentAccount(generation) else { return }
            let remove = delivered.compactMap { notice -> String? in
                let info = notice.request.content.userInfo
                guard info["account"] as? String == owner, let thread = info["thread"] as? String,
                      info["notice"] as? String == "message" || info["notice"] as? String == "reaction" else { return nil }
                let audible = NoticePlanner.audible(muted: info["muted"] as? Bool == true || model.chats.first(where: { $0.id == thread })?.muted == true,
                    localMute: model.keep.muted(thread), forViewer: info["notice"] as? String == "message" && info["for_viewer"] as? Bool == true,
                    mentionsWhenMuted: model.keep.mentionsWhenMuted(thread))
                return audible ? nil : notice.request.identifier
            }
            center.removeDeliveredNotifications(withIdentifiers: remove)
        }
    }

    static func unsent(_ thread: String) async {
        let model = Model.shared
        guard let owner = model.account else { return }
        let generation = model.accountGeneration, stamp = lifetime
        let content = UNMutableNotificationContent()
        content.title = "Your reply wasn’t sent"
        content.body = "Open Pigeon to try again."
        content.userInfo = ["account": owner, "thread": thread, "notice": "unsent"]
        let id = NoticeIdentity.make(account: owner, kind: "unsent", id: thread)
        _ = await add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) {
            stamp == lifetime && model.account == owner && model.isCurrentAccount(generation)
        }
    }

    static func ask() {
        guard UserDefaults.standard.object(forKey: Choice.notices) == nil, !Model.shared.demo else { return }
        Task { UserDefaults.standard.set(await allow(), forKey: Choice.notices); privacyChanged() }
    }

    static func allow() async -> Bool { (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false }

    /// Reminders are independent of message alerts, and work without a connection.
    static func remind(_ message: Message, in chat: String, at: Date) async {
        let model = Model.shared
        guard let owner = model.account else { return }
        let generation = model.accountGeneration, accountStamp = accountLifetime
        @MainActor func current() -> Bool { accountStamp == accountLifetime && model.account == owner && model.isCurrentAccount(generation) }
        let allowed = await allow()
        guard current() else { return }
        guard allowed else { Toast.say("Turn on notifications for reminders on this device."); return }
        let content = UNMutableNotificationContent()
        let stamp = lifetime
        let shows = policy(model).reminderContent
        content.title = shows ? "Reminder from you" : "Pigeon"
        content.body = shows ? chat + ": " + message.short : "Message reminder"
        content.sound = .default
        content.categoryIdentifier = "reminder"
        let due = max(at, Date(timeIntervalSinceNow: 1))
        content.userInfo = ["account": owner, "thread": message.thread, "message": message.id, "notice": "reminder", "remind_at": due.timeIntervalSince1970]
        let trigger = UNTimeIntervalNotificationTrigger(timeInterval: max(1, due.timeIntervalSinceNow), repeats: false)
        let id = NoticeIdentity.make(account: owner, kind: "reminder", id: message.id)
        var added = await add(UNNotificationRequest(identifier: id, content: content, trigger: trigger)) { current() && stamp == lifetime }
        // A lock or preview change during the add must not lose the scheduled reminder.
        if !added, current(), stamp != lifetime {
            content.title = "Pigeon"; content.subtitle = ""; content.body = "Message reminder"
            let remaining = UNTimeIntervalNotificationTrigger(timeInterval: max(1, due.timeIntervalSinceNow), repeats: false)
            added = await add(UNNotificationRequest(identifier: id, content: content, trigger: remaining), valid: current)
        }
        guard current() else { return }
        Toast.say(added ? "Reminder set" : "Couldn’t save this change")
    }

    static func clear() { accountChanged() }

    static func schedule() {
        guard Choice.on(Choice.notices) else { return }
        let request = BGAppRefreshTaskRequest(identifier: task)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 10 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    /// One check at a time per account; reentrant refreshes must not announce the same snapshot twice.
    static func check(_ model: Model) async {
        guard let owner = model.account, !model.demo, checking == nil else { return }
        let ticket = UUID(), generation = model.accountGeneration, stamp = lifetime
        checking = ticket
        defer { if checking == ticket { checking = nil } }
        @MainActor func current() -> Bool { !Task.isCancelled && stamp == lifetime && model.account == owner && model.isCurrentAccount(generation) }
        let now = milliseconds()
        let saved = model.keep.saved
        // First sync's history stays quiet; an earlier installation migrates from its last timestamp.
        guard saved.noticeSince != nil || saved.toldUntil != nil || model.online else { return }
        let began = saved.noticeSince ?? NoticePlanner.legacySince(saved.toldUntil) ?? now
        let since = NoticePlanner.since(began: began, now: now)
        let delivered = await center.deliveredNotifications()
        guard current() else { return }
        let messages = delivered.filter { $0.request.content.userInfo["account"] as? String == owner && $0.request.content.userInfo["notice"] as? String == "message" }
        let active = Array(Set(messages.compactMap { $0.request.content.userInfo["message"] as? String }).prefix(NoticePlanner.maxPosted))
        // Photo saving needs the original kind, which the hidden-content snapshot deliberately masks.
        let readContent = policy(model).content || Choice.on(Choice.savePhotos)
        if let found = try? await model.ask("incoming", ["after_ms": since, "after_row": saved.noticeRow ?? 0,
                                                       "active": active, "previews": readContent, "limit": 50]) {
            guard current() else { return }
            if let head = NoticePlanner.number(found["head"]) {
                let rows = found.rows("rows").compactMap(NoticeMessage.init)
                let still = Set(found.rows("active").compactMap(NoticeMessage.init).filter { row in
                    (row.expires == nil || row.expires! > now) && NoticePlanner.audible(muted: row.muted || model.chats.first(where: { $0.id == row.thread })?.muted == true,
                        localMute: model.keep.muted(row.thread), forViewer: row.forViewer, mentionsWhenMuted: model.keep.mentionsWhenMuted(row.thread))
                }.map(\.id))
                let gone = messages.filter { !still.contains($0.request.content.userInfo["message"] as? String ?? "") }.map { $0.request.identifier }
                center.removeDeliveredNotifications(withIdentifiers: gone)
                // Persist export candidates before advancing the independent notification cursor.
                queuePhotos(found.rows("rows"), owner, model, valid: current)
                if saved.noticeRow != head || saved.noticeSince != began {
                    model.keep.change { $0.noticeRow = head; $0.noticeSince = began }
                    // Persist before the first add, so a terminated refresh does not replay its alerts.
                    model.keep.write()
                }
                let fresh = NoticePlanner.messages(rows, account: owner, since: since, now: now)
                for row in fresh.suffix(12) {
                    guard current() else { return }
                    let settings = policy(model)
                    guard settings.enabled else { break }
                    if visible(row.thread, at: row.at, model) { continue }
                    let chat = model.chats.first { $0.id == row.thread }
                    guard NoticePlanner.audible(muted: row.muted || chat?.muted == true, localMute: model.keep.muted(row.thread),
                        forViewer: row.forViewer, mentionsWhenMuted: model.keep.mentionsWhenMuted(row.thread)) else { continue }
                    let content = UNMutableNotificationContent()
                    content.title = settings.content ? row.name ?? row.title ?? "New message" : "Pigeon"
                    if settings.content {
                        if chat?.group == true { content.subtitle = chat?.name ?? "" }
                        else if let title = row.title, title != row.name { content.subtitle = title }
                        content.body = row.body.isEmpty ? (Kind(rawValue: row.kind) ?? .other).words : row.body
                        if content.body.isEmpty { content.body = "New message" }
                    } else { content.body = "New message" }
                    content.threadIdentifier = NoticeIdentity.make(account: owner, kind: "chat", id: row.thread)
                    content.categoryIdentifier = settings.actions ? "message" : "private-message"
                    content.userInfo = ["account": owner, "thread": row.thread, "message": row.id, "notice": "message",
                                        "muted": row.muted || chat?.muted == true, "for_viewer": row.forViewer]
                    content.sound = .default
                    let id = NoticeIdentity.make(account: owner, kind: "message", id: row.id)
                    _ = await add(UNNotificationRequest(identifier: id, content: content, trigger: nil), valid: current)
                    guard current() else { return }
                }
            }
        }
        guard current() else { return }
        // Even an empty or failed incoming snapshot may follow a transient export failure.
        await savePhotos([], owner, model, valid: current)
        guard current() else { return }
        await checkReactions(model, owner, delivered, valid: current)
        guard current() else { return }
        let front = UIApplication.shared.applicationState == .active && !model.hidden
        let count = model.chats.filter { $0.unread && !$0.muted && !model.keep.muted($0.id) }.count
        try? await center.setBadgeCount(front || !policy(model).enabled ? 0 : count)
    }

    private static func checkReactions(_ model: Model, _ owner: String, _ delivered: [UNNotification], valid: @MainActor () -> Bool) async {
        let posted = delivered.filter { $0.request.content.userInfo["account"] as? String == owner && $0.request.content.userInfo["notice"] as? String == "reaction" }
        guard policy(model).enabled && policy(model).content else {
            reactions = nil
            center.removeDeliveredNotifications(withIdentifiers: posted.map { $0.request.identifier })
            return
        }
        let now = milliseconds()
        var news = reactions ?? NoticeReactions(startedAt: now)
        let numbers = Array(Set(posted.compactMap { NoticePlanner.number($0.request.content.userInfo["seq"]) }).prefix(NoticePlanner.maxPosted))
        guard let found = try? await model.ask("incoming_reactions", ["after": news.after, "since_ms": news.since(now), "posted": numbers, "previews": true]) else { return }
        guard valid(), policy(model).enabled && policy(model).content, let head = NoticePlanner.number(found["head"]),
              let standing = found["standing"] as? [NSNumber] else { return }
        let still = Set(standing.compactMap { NoticePlanner.number($0) })
        let gone = posted.filter {
            let info = $0.request.content.userInfo, thread = info["thread"] as? String ?? ""
            return !still.contains(NoticePlanner.number(info["seq"]) ?? 0) || model.keep.muted(thread) || model.chats.first(where: { $0.id == thread })?.muted == true
        }.map { $0.request.identifier }
        center.removeDeliveredNotifications(withIdentifiers: gone)
        let fresh = news.consume(head: head, rows: found.rows("rows").compactMap(NoticeReaction.init), account: owner, now: now)
        reactions = news
        for row in fresh.suffix(12) {
            guard valid() else { return }
            guard policy(model).enabled && policy(model).content else { reactions = nil; return }
            if visible(row.thread, at: row.at, model) { continue }
            guard NoticePlanner.audible(muted: row.muted || model.chats.first(where: { $0.id == row.thread })?.muted == true, localMute: model.keep.muted(row.thread)) else { continue }
            let content = UNMutableNotificationContent()
            content.title = row.name ?? "New reaction"
            if let title = row.title, title != row.name { content.subtitle = title }
            content.body = row.body
            content.threadIdentifier = NoticeIdentity.make(account: owner, kind: "chat", id: row.thread)
            content.categoryIdentifier = "reaction"
            content.userInfo = ["account": owner, "thread": row.thread, "message": row.message, "seq": row.seq, "notice": "reaction"]
            content.sound = .default
            let id = NoticeIdentity.make(account: owner, kind: "reaction", id: row.message, sender: row.sender)
            _ = await add(UNNotificationRequest(identifier: id, content: content, trigger: nil), valid: valid)
            guard valid() else { return }
        }
    }

    private static func visible(_ thread: String, at: UInt64, _ model: Model) -> Bool {
        UIApplication.shared.applicationState == .active && !model.hidden && (model.shows(thread) || Double(at) < openedAt.timeIntervalSince1970 * 1_000)
    }

    private static func milliseconds() -> UInt64 { UInt64(max(0, Date().timeIntervalSince1970 * 1_000)) }

    /// An add can finish after a switch or privacy change: withdraw its result in that case.
    private static func add(_ request: UNNotificationRequest, valid: @MainActor () -> Bool) async -> Bool {
        guard valid() else { return false }
        do { try await center.add(request) } catch { return false }
        guard valid() else {
            center.removePendingNotificationRequests(withIdentifiers: [request.identifier])
            center.removeDeliveredNotifications(withIdentifiers: [request.identifier])
            return false
        }
        return true
    }

    // MARK: Automatic photo saving

    private static var photoLifetime = 0
    private static var photoSaving: UUID?
    private static var photoContext: (account: String, generation: Int, keep: ObjectIdentifier)?
    private static var photoChangesAccount = false
    private static var photoBlocked: Bool?
    private static var photoProtected = false, photoInactive = false

    private static func photoAccessible(_ model: Model) -> Bool {
        !model.demo && !model.hidden && !photoProtected && UIApplication.shared.isProtectedDataAvailable
            && (!Choice.on(Choice.lock) || (!photoInactive && UIApplication.shared.applicationState == .active))
    }

    private static func storePhotos(_ queue: AutoSave.Queue, _ model: Model) {
        guard model.keep.saved.photoSaves != queue else { return }
        model.keep.change { $0.photoSaves = queue }
        model.keep.write()
    }

    private static func discardPhotoSaves(_ model: Model) {
        guard let owner = model.account, let since = Choice.photoSaveStart ?? model.keep.saved.photoSaves?.since else { return }
        var queue = model.keep.saved.photoSaves?.scoped(account: owner, since: since) ?? AutoSave.Queue(account: owner, since: since)
        queue.discard(before: AutoSave.milliseconds())
        storePhotos(queue, model)
    }

    private static func photosAccountChanged(_ model: Model) {
        photoLifetime &+= 1; photoSaving = nil
        discardPhotoSaves(model)
        photoContext = nil; photoChangesAccount = true
    }

    private static func photoPrivacyChanged(_ model: Model) {
        let blocked = !Choice.on(Choice.savePhotos) || !photoAccessible(model)
        if blocked || photoBlocked == true {
            photoLifetime &+= 1; photoSaving = nil
            // Exclude arrivals while locked, as well as work discovered before the lock.
            discardPhotoSaves(model)
        }
        photoBlocked = blocked
    }

    @discardableResult
    private static func queuePhotos(_ rows: [Row], _ me: String, _ model: Model, valid: @MainActor () -> Bool) -> AutoSave.Queue? {
        guard valid(), model.account == me, model.isCurrentAccount(model.accountGeneration) else { return nil }
        photoPrivacyChanged(model)
        guard Choice.on(Choice.savePhotos), photoAccessible(model) else { return nil }
        guard let since = Choice.photoSaveStart else {
            // An earlier installation had only a Boolean. Establish its boundary without backfilling.
            Choice.chooseSavePhotos(true)
            return nil
        }
        let generation = model.accountGeneration, keep = ObjectIdentifier(model.keep)
        var queue = model.keep.saved.photoSaves?.scoped(account: me, since: since) ?? AutoSave.Queue(account: me, since: since)
        if photoChangesAccount || photoContext.map({ $0.account != me || $0.generation != generation || $0.keep != keep }) == true {
            photoLifetime &+= 1; photoSaving = nil
            queue.discard(before: AutoSave.milliseconds())
        }
        photoContext = (me, generation, keep); photoChangesAccount = false
        queue.append(rows)
        storePhotos(queue, model)
        return queue
    }

    /// Wake existing candidates when data saver becomes false; this never queries older photos.
    static func resumePhotoSaves(_ model: Model) async {
        guard let owner = model.account else { return }
        let generation = model.accountGeneration
        await savePhotos([], owner, model) { model.account == owner && model.isCurrentAccount(generation) }
    }

    private static func savePhotos(_ rows: [Row], _ me: String, _ model: Model, valid: @escaping @MainActor () -> Bool) async {
        guard let queue = queuePhotos(rows, me, model, valid: valid), !model.sparing, photoSaving == nil else { return }
        let generation = model.accountGeneration, media = model.media, keep = model.keep, since = queue.since
        let ticket = UUID(), stamp = photoLifetime
        photoSaving = ticket
        defer { if photoSaving == ticket { photoSaving = nil } }
        @MainActor func sameAccount() -> Bool {
            model.account == me && model.isCurrentAccount(generation) && model.keep === keep
        }
        @MainActor func current() -> Bool {
            valid() && !Task.isCancelled && stamp == photoLifetime && Choice.photoSaveStart == since
                && sameAccount() && model.media === media && photoAccessible(model) && !model.sparing
        }
        for photo in queue.pending {
            guard current() else { return }
            guard keep.saved.photoSaves?.pending.contains(where: { $0.matches(photo) }) == true,
                  keep.saved.photoSaves?.recent.contains(where: { $0.matches(photo) }) != true else { continue }
            let message = Message(photo.row, me: me)
            let permission = AutoSaveGuard(current: current) { await media.autoSaveAllowed(message, since: since) }
            var result = await Saving.save(message, media, quiet: true, autoSave: permission)
            if result == .retry, current() {
                // A definite policy refusal is final. An unavailable read, file or Photos library can retry.
                let allowed = try? await model.ask("photo_savable", ["message": photo.id, "since_ms": since], in: photo.thread)
                if current(), allowed?["savable"] as? Bool == false { result = .skipped }
            }
            guard sameAccount() else { return }
            if var next = keep.saved.photoSaves, next.account == me, result == .saved || current() {
                next.finish(photo, result)
                storePhotos(next, model)
            }
            guard current() else { return }
        }
    }

    private static func openWhenUnlocked(_ model: Model) {
        guard let open = pendingOpen, open.owner == model.account, !policy(model).locked, UIApplication.shared.applicationState == .active else { return }
        pendingOpen = nil
        let generation = model.accountGeneration, stamp = lifetime
        Task {
            guard stamp == lifetime, model.account == open.owner, model.isCurrentAccount(generation), !policy(model).locked else { return }
            await model.show(thread: open.thread, jump: open.message, account: open.owner)
        }
    }

    private final class Post: NSObject, UNUserNotificationCenterDelegate {
        func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                    withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) {
            Task { @MainActor in
                let model = Model.shared, content = notification.request.content, info = notification.request.content.userInfo
                let settings = policy(model), reminder = info["notice"] as? String == "reminder"
                let generic = content.title == "Pigeon" && content.subtitle.isEmpty && (content.body == "New message" || content.body == "Message reminder")
                guard settings.accepts(info["account"] as? String, current: model.account, action: false),
                      settings.enabled || reminder, settings.content || generic else { done([]); return }
                done([.banner, .sound])
            }
        }

        func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
            let info = response.notification.request.content.userInfo, action = response.actionIdentifier
            let words = (response as? UNTextInputNotificationResponse)?.userText ?? ""
            Task { @MainActor in
                defer { done() }
                let model = Model.shared, stamp = lifetime
                for _ in 0..<25 where model.account == nil && model.opening {
                    try? await Task.sleep(nanoseconds: 200_000_000)
                    guard stamp == lifetime else { return }
                }
                let quick = action == "reply" || action == "read"
                guard policy(model).accepts(info["account"] as? String, current: model.account, action: quick),
                      let owner = info["account"] as? String, let thread = info["thread"] as? String, !thread.isEmpty else { return }
                if quick {
                    guard info["notice"] as? String == "message", mayAnswer(model) else { return }
                    await model.answer(thread, action == "reply" ? words : nil, account: owner)
                } else if action == UNNotificationDefaultActionIdentifier {
                    pendingOpen = (owner, thread, info["message"] as? String)
                    openWhenUnlocked(model)
                }
            }
        }
    }
}
