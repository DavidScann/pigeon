import Foundation

/// Build with Pigeon/NoticePlanner.swift using the local Swift compiler; no Apple SDK or account.
@main struct NoticePlannerChecks {
    private static var checks = 0

    static func check(_ condition: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1
        precondition(condition(), "NoticePlannerChecks:\(line): \(why)")
    }

    static func message(_ id: String, sender: String = "peer", at: UInt64 = 1_000, expires: UInt64? = nil) -> NoticeMessage {
        var row: [String: Any] = ["id": id, "thread": "chat", "sender": sender, "at": at, "body": "synthetic", "kind": "Text"]
        if let expires { row["expires_ms"] = expires }
        return NoticeMessage(row)!
    }

    static func reaction(_ seq: UInt64, sender: String = "peer", at: UInt64 = 1_000) -> NoticeReaction {
        NoticeReaction(["seq": seq, "message": "mine", "thread": "chat", "sender": sender,
                        "at": at, "emoji": "❤️", "body": "Reacted ❤️ to your photo"])!
    }

    static func main() {
        let open = NoticePrivacy(enabled: true, previews: true, lockEnabled: false, locked: false)
        check(open.content && open.actions && open.reminderContent, "normal previews and actions")
        let enabledLock = NoticePrivacy(enabled: true, previews: true, lockEnabled: true, locked: false)
        check(enabledLock.content && !enabledLock.actions, "device authentication cannot bypass the app lock")
        check(!enabledLock.reminderContent, "a future reminder cannot predict whether the app will be locked")
        let locked = NoticePrivacy(enabled: true, previews: true, lockEnabled: true, locked: true)
        check(!locked.content && !locked.actions && !locked.reminderContent, "nothing sensitive under the lock")
        let hidden = NoticePrivacy(enabled: true, previews: false, lockEnabled: false, locked: false)
        check(!hidden.content && !hidden.actions && !hidden.reminderContent, "previews off hides content and actions")
        let off = NoticePrivacy(enabled: false, previews: true, lockEnabled: false, locked: false)
        check(!off.actions && off.reminderContent, "reminders keep their independent notification permission")
        check(open.accepts("a", current: "a", action: true), "matching account may answer")
        check(!locked.accepts("a", current: "a", action: true), "old action cannot bypass a lock")
        check(!hidden.accepts("a", current: "a", action: true), "old action cannot bypass previews off")
        check(!off.accepts("a", current: "a", action: true), "old action cannot bypass alerts off")
        for owner: String? in [nil, "", "b"] {
            check(!open.accepts(owner, current: "a", action: false), "unscoped and inactive accounts do not navigate")
            check(!open.accepts(owner, current: "a", action: true), "unscoped and inactive accounts cannot send or read")
        }
        check(!open.accepts("a", current: nil, action: false), "nothing routes before an account is restored")
        check(locked.accepts("a", current: "a", action: false), "a normal tap can wait for the app to unlock")

        let identifier = NoticeIdentity.make(account: "a", kind: "message", id: "b:c")
        check(identifier != NoticeIdentity.make(account: "a:b", kind: "message", id: "c"), "account and message delimiters cannot collide")
        check(identifier != NoticeIdentity.make(account: "b", kind: "message", id: "b:c"), "identical message IDs in different accounts stay separate")
        check(identifier != NoticeIdentity.make(account: "a", kind: "reaction", id: "b:c"), "reaction IDs never replace message or reminder IDs")
        check(NoticeIdentity.make(account: "a", kind: "reaction", id: "m:p", sender: "q") !=
              NoticeIdentity.make(account: "a", kind: "reaction", id: "m", sender: "p:q"), "reactor/message identity is unambiguous")

        let inputs = [message("new"), message("new"), message("own", sender: "me"), message("history", at: 999),
                      message("expired", expires: 1_099), message("due-now", expires: 1_100), message("late-arrival", at: 1_000)]
        check(NoticePlanner.messages(inputs, account: "me", since: 1_000, now: 1_100).map(\.id) == ["new", "late-arrival"],
              "only live new incoming messages, once, including equal timestamps")
        check(!NoticePlanner.audible(muted: true, localMute: false), "server mute")
        check(!NoticePlanner.audible(muted: false, localMute: true), "device mute")
        check(!NoticePlanner.audible(muted: true, localMute: true, forViewer: true), "mentions cannot bypass mute by default")
        for server in [false, true] {
            for local in [false, true] {
                for mentioned in [false, true] {
                    for chosen in [false, true] {
                        check(NoticePlanner.audible(muted: server, localMute: local, forViewer: mentioned, mentionsWhenMuted: chosen) ==
                              (!(server || local) || (mentioned && chosen)), "mute exception needs both a targeted message and explicit permission")
                    }
                }
            }
        }
        check(NoticePlanner.since(began: 0, now: NoticePlanner.messageAge + 2) == 2, "catch-up never replays messages older than a day")
        check(NoticePlanner.since(began: 1_000, now: 1_100) == 1_000, "first sync cannot announce imported history")
        check(NoticePlanner.legacySince(999) == 1_000 && NoticePlanner.legacySince(999.5) == 1_000, "the old timestamp is consumed, including fractional first-sync baselines")
        check(NoticePlanner.legacySince(nil) == nil && NoticePlanner.legacySince(-1) == nil, "a missing or damaged legacy cursor starts fresh")

        var news = NoticeReactions(startedAt: 1_000)
        check(news.consume(head: 4, rows: [reaction(4)], account: "me", now: 1_100).isEmpty, "first reaction snapshot only establishes a baseline")
        let fresh = news.consume(head: 9, rows: [reaction(4), reaction(5), reaction(5), reaction(6, sender: "me"),
                reaction(7, at: 999), reaction(8), reaction(10)], account: "me", now: 1_100)
        check(fresh.map(\.seq) == [5, 8], "repeated, own, old and out-of-snapshot reactions stay quiet")
        check(news.consume(head: 9, rows: [reaction(5), reaction(8)], account: "me", now: 1_100).isEmpty, "a second refresh does not repeat reactions")
        check(news.consume(head: 3, rows: [], account: "me", now: 1_100).isEmpty && news.after == 9, "removing the newest reaction never moves the baseline backwards")
        check(news.since(NoticePlanner.reactionAge + 2_000) == 2_000, "reaction catch-up is limited to ten minutes")
        check(news.consume(head: 10, rows: [reaction(10, at: 1_999)], account: "me", now: NoticePlanner.reactionAge + 2_000).isEmpty, "old reaction newly imported after a reconnect stays quiet")
        news = NoticeReactions(startedAt: 2_000)
        check(news.consume(head: 20, rows: [reaction(20, at: 2_000)], account: "me", now: 2_000).isEmpty, "reenabling previews or switching accounts resets the reaction baseline")

        check(NoticePlanner.number(NSNumber(value: 42)) == 42, "JSON integers")
        for bad: Any in [NSNumber(value: true), NSNumber(value: -1), NSNumber(value: 1.5), NSNumber(value: Double.infinity), "123"] {
            check(NoticePlanner.number(bad) == nil, "damaged notification numbers cannot advance cursors")
        }
        check(NoticeMessage(["id": "m", "thread": "", "sender": "peer", "at": 1]) == nil, "a malformed message has no destination")
        check(NoticeReaction(["seq": 1, "message": "m", "thread": "t", "sender": "peer", "at": 1, "emoji": "", "body": "gone"]) == nil, "removed reactions cannot become alerts")
        print("NoticePlannerChecks: \(checks) checks passed")
    }
}
