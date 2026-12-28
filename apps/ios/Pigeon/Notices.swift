import BackgroundTasks
import SwiftUI
import UserNotifications

/// Tells of new messages while the app runs, and when iOS lets it look for some. There is no push:
/// a sideloaded app cannot have it.
@MainActor enum Notices {
    static let task = "moe.saltcute.pigeon.refresh"
    private static let post = Post()

    /// Everything saved before this moment is on screen anyway once the app is opened.
    private static var openedAt = Date()

    static func opened() {
        openedAt = Date()
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
    }

    static func ready() {
        UNUserNotificationCenter.current().delegate = post
        let reply = UNTextInputNotificationAction(identifier: "reply", title: "Reply", options: .authenticationRequired, textInputButtonTitle: "Send", textInputPlaceholder: "Message")
        let read = UNNotificationAction(identifier: "read", title: "Mark as read", options: .authenticationRequired)
        UNUserNotificationCenter.current().setNotificationCategories([UNNotificationCategory(identifier: "message", actions: [reply, read], intentIdentifiers: [])])
    }

    /// Says that an answer given in a notice did not go out.
    static func unsent(_ thread: String) async {
        let content = UNMutableNotificationContent()
        content.title = "Your reply wasn’t sent"
        content.body = "Open Pigeon to try again."
        content.userInfo = ["thread": thread]
        try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "unsent-" + thread, content: content, trigger: nil))
    }

    static func ask() {
        guard UserDefaults.standard.object(forKey: Choice.notices) == nil, !Model.shared.demo else { return }
        Task { UserDefaults.standard.set(await allow(), forKey: Choice.notices) }
    }

    /// Whether iOS lets the app show notices; asks the first time.
    static func allow() async -> Bool { (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])) ?? false }

    /// A message to be reminded of later. It works without a connection.
    static func remind(_ message: Message, in chat: String, at: Date) async {
        guard await allow() else { Toast.say("Turn on notifications for reminders on this device."); return }
        let content = UNMutableNotificationContent()
        content.title = "Reminder from you"
        content.body = Choice.on(Choice.previews, or: true) ? chat + ": " + message.short : "Open message"
        content.sound = .default
        content.userInfo = ["thread": message.thread, "message": message.id]
        let trigger = UNTimeIntervalNotificationTrigger(timeInterval: max(1, at.timeIntervalSinceNow), repeats: false)
        let added = (try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "remind-" + message.id, content: content, trigger: trigger))) != nil
        Toast.say(added ? "Reminder set" : "Couldn’t save this change")
    }

    /// At sign-out. Reminders name a chat of the account, so they go too.
    static func clear() {
        UNUserNotificationCenter.current().removeAllPendingNotificationRequests()
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
        UNUserNotificationCenter.current().setBadgeCount(0) { _ in }
    }

    static func schedule() {
        guard Choice.on(Choice.notices) else { return }
        let request = BGAppRefreshTaskRequest(identifier: task)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 10 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    /// Tells of what came since the last look.
    static func check(_ model: Model) async {
        guard let me = model.account, !model.demo else { return }
        let front = UIApplication.shared.applicationState == .active && !model.hidden
        guard let after = model.keep.saved.toldUntil else {
            // Nothing was told of yet, so everything saved up to now is old.
            if model.online { model.keep.change { $0.toldUntil = Date().timeIntervalSince1970 * 1000 } }
            return
        }
        guard let found = try? await model.ask("incoming", ["after_ms": Int(after), "after_id": model.keep.saved.toldId ?? "", "limit": 50]) else { return }
        let rows = found.rows("rows")
        guard let last = rows.max(by: { ($0.number("at"), $0.text("id")) < ($1.number("at"), $1.text("id")) }) else { return }
        model.keep.change { $0.toldUntil = last["at"] as? Double; $0.toldId = last.text("id") }
        if Choice.on(Choice.savePhotos) { await savePhotos(rows, me, model) }
        guard Choice.on(Choice.notices) else { return }
        for row in rows.suffix(12) where row.text("sender") != me {
            let thread = row.text("thread")
            let chat = model.chats.first { $0.id == thread }
            if front && (model.shows(thread) || row.date("at") < openedAt) { continue }
            guard let chat, !(chat.muted || model.keep.muted(thread)) || row.flag("for_viewer") else { continue }
            let content = UNMutableNotificationContent()
            let sender = row.words("sender_name") ?? "New message"
            if Choice.on(Choice.previews, or: true) {
                content.title = sender
                if chat.group { content.subtitle = chat.name }
                content.body = row.words("body") ?? (Kind(rawValue: row.text("kind")) ?? .other).words
            } else {
                content.title = "Pigeon"
                content.body = "New message"
            }
            content.threadIdentifier = thread
            content.categoryIdentifier = "message"
            content.userInfo = ["thread": thread]
            content.sound = .default
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: row.text("id"), content: content, trigger: nil))
        }
        try? await UNUserNotificationCenter.current().setBadgeCount(front ? 0 : model.chats.filter { $0.unread && !$0.muted }.count)
    }

    /// Never one that is meant to disappear.
    private static func savePhotos(_ rows: [Row], _ me: String, _ model: Model) async {
        for row in rows where Kind(rawValue: row.text("kind")) == .image && row.text("sender") != me {
            guard let info = await model.info(row.text("thread")), info.timer >> 1 <= 0, !info.held else { continue }
            let photo = Message(row, me: me)
            Task { await Saving.save(photo, model.media, quiet: true) }
        }
    }

    private final class Post: NSObject, UNUserNotificationCenterDelegate {
        func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                    withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) { done([.banner, .sound]) }

        func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
            let about = response.notification.request.content.userInfo, thread = about["thread"] as? String, message = about["message"] as? String
            let action = response.actionIdentifier, words = (response as? UNTextInputNotificationResponse)?.userText ?? ""
            Task { @MainActor in
                if let thread {
                    if action == "reply" { await Model.shared.answer(thread, words) } else if action == "read" { await Model.shared.answer(thread, nil) }
                    else { await Model.shared.show(thread: thread, jump: message) }
                }
                done()
            }
        }
    }
}
