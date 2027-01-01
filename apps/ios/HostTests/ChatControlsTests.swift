import Foundation

@main @MainActor struct ChatControlsTests {
    private static var checks = 0
    private static func check(_ value: @autoclosure () -> Bool, _ message: String) {
        checks += 1
        precondition(value(), message)
    }

    static func main() async throws {
        try timers()
        capabilities()
        await scopes()
        await failures()
        await lifecycle()
        print("Chat controls: \(checks) production timer, capability and mute checks passed")
    }

    private static func timers() throws {
        for raw in [-100, -1, 0, 1] {
            let timer = ChatExpiry(raw)
            check(timer == .off && timer.label == "Off" && timer.notice == nil, "Off and unknown settings do not create a timer")
            check(timer.choices == [.off, .day], "Off is normalized to exactly one checked choice")
        }
        for (seconds, label) in [(1, "1 second"), (59, "59 seconds"), (60, "1 minute"),
                                 (3_600, "1 hour"), (86_400, "24 hours"), (172_800, "2 days")] {
            let timer = ChatExpiry(seconds << 1)
            check(timer.seconds == seconds && !timer.afterSeen, "Seconds are decoded from the high bits")
            check(timer.label == label && timer.notice == "Messages disappear after \(label)", "Header and details preserve the actual duration")
            check(timer.choices.filter { $0 == timer }.count == 1, "Exactly the current raw option is selected")
            check(timer.choices.compactMap(\.secondsToSend) == [0, 86_400], "Only Android’s offered Off/day writes are exposed")
            let seen = ChatExpiry(seconds << 1 | 1)
            check(seen.afterSeen && seen.label == "After being seen", "After-seen does not masquerade as the same duration")
            check(seen.notice == "Messages disappear after being seen", "Open chat announces after-seen mode")
            check(seen.secondsToSend == nil && seen.choices.last == seen, "Current after-seen mode stays read-only")
            check(seen.choices.filter { $0 == seen }.count == 1 && seen != timer, "After-seen and timed expiry have distinct selected options")
        }
        check(ChatExpiry.day.secondsToSend == 86_400 && ChatExpiry.off.secondsToSend == 0, "Outgoing settings use seconds, never the encoded raw value")
        check(ChatExpiry.notice(setting: -1, disappearing: false) == nil, "No badge for chats without disappearing messages")
        check(ChatExpiry.notice(setting: -1, disappearing: true) == "Disappearing messages are on for this chat.", "Plain disappearing chats without a readable duration retain their notice")
        check(ChatExpiry.notice(setting: 120, disappearing: true) == "Messages disappear after 1 minute", "Known timer takes precedence over the generic notice")
        let data = Data("{\"encrypted\":true,\"kind\":15,\"timer\":172801,\"disappearing\":true}".utf8)
        let row = try JSONSerialization.jsonObject(with: data) as! Row
        let info = Info(row)
        check(info.timer == 172_801 && info.disappearing && ChatExpiry(info.timer).afterSeen, "Real bridge JSON preserves the mode bit")
    }

    private static func capabilities() {
        for (row, timed, mute) in [
            (["kind": 1, "folder": "inbox"] as Row, false, true),
            (["kind": 2, "member": true, "folder": "inbox"], false, true),
            (["kind": 2, "member": false, "listed": true, "folder": "inbox"], false, false),
            (["encrypted": true, "kind": 15, "folder": "inbox"], true, false),
            (["encrypted": true, "kind": 15, "folder": "archived"], true, false),
            (["encrypted": true, "kind": 16, "member": true, "folder": "inbox"], false, false),
            (["encrypted": true, "kind": 15, "blocked": true, "folder": "inbox"], false, false),
            (["encrypted": true, "kind": 1, "folder": "inbox"], false, false),
            ([:], false, false)
        ] {
            let info = Info(row)
            check(info.timed == timed && info.mute == mute, "Available controls follow Rust/Android chat capabilities")
        }
        for folder in ["requests", "spam", "hidden"] {
            check(!Info(["kind": 1, "folder": folder]).mute, "Held chats cannot change account mute")
            check(!Info(["encrypted": true, "kind": 15, "folder": folder]).timed, "Held chats cannot change the timer")
        }
        check(ChatMuteScope.summary(device: false, account: false) == nil, "No muted summary without a mute")
        check(ChatMuteScope.summary(device: true, account: false) == "Muted on this device", "Device-only status is explicit")
        check(ChatMuteScope.summary(device: false, account: true) == "Muted on your account (all devices)", "Account-only status is explicit")
        check(ChatMuteScope.summary(device: true, account: true) == "Muted on this device and on your account", "Both independent scopes remain visible")
        for scope in ChatMuteScope.allCases {
            check(scope.action(muted: false).contains(scope == .device ? "this device only" : "all devices"), "Mute names its scope")
            check(scope.action(muted: true).contains(scope == .device ? "this device only" : "all devices"), "Unmute names its scope")
        }
    }

    private static func scopes() async {
        for connected in [false, true] {
            for minutes: Int? in [nil, 0, 15, 60, 480, 1440] {
                let model = ChatControlsModel()
                model.online = connected
                model.value = Info(["kind": 1, "folder": "inbox", "mute_until_ms": -1.0])
                model.keep.muted["room"] = -1
                let before = Date().timeIntervalSince1970
                let notified = Notices.changes
                await model.mute("room", minutes: minutes, scope: .device)
                check(model.reads == 0 && model.changes.isEmpty, "Device scope never reads or writes the account mute, online or offline")
                check(model.keep.writes.count == 1 && Notices.changes == notified + 1, "Device scope updates notification planning once")
                if minutes == 0 {
                    check(model.keep.muted["room"] == nil, "Device unmute removes only the local deadline")
                } else if let minutes {
                    let until = model.keep.muted["room"]!
                    check(until >= before + Double(minutes) * 60 && until <= Date().timeIntervalSince1970 + Double(minutes) * 60, "Local durations use seconds")
                } else { check(model.keep.muted["room"] == -1, "Local indefinite mute has no deadline") }
                check(model.value?.muted == true, "Local actions preserve account mute")
            }
        }
        for local: Double? in [nil, -1, Date().timeIntervalSince1970 + 1000] {
            for minutes: Int? in [nil, 0, 15, 1440] {
                let model = ChatControlsModel()
                model.keep.muted["room"] = local
                let before = Int(Date().timeIntervalSince1970 * 1000)
                let notified = Notices.changes
                await model.mute("room", minutes: minutes, scope: .account)
                check(model.changes.count == 1 && model.reads == 1, "Account action is capability-checked and submitted once")
                let request = model.changes[0]
                check(request.operation == "mute" && request.thread == "room", "Account action targets the chosen chat")
                if let minutes {
                    if minutes == 0 { check(request.until == 0, "Account unmute sends the zero sentinel") }
                    else { check(request.until! >= before + minutes * 60_000, "Account deadlines use milliseconds") }
                } else { check(request.until == -1, "Account indefinite mute sends the minus-one sentinel") }
                check(model.keep.writes.isEmpty && model.keep.muted["room"] == local, "Every account mute/unmute preserves the separate local choice")
                check(Notices.changes == notified && request.done.contains("all devices"), "Account action does not claim a device-only change")
            }
        }
    }

    private static func failures() async {
        for minutes: Int? in [nil, 0, 15] {
            let offline = ChatControlsModel()
            offline.online = false
            await offline.mute("room", minutes: minutes, scope: .account)
            check(offline.reads == 0 && offline.changes.isEmpty && offline.keep.writes.isEmpty, "Offline account action never silently becomes a local action")
            for info: Info? in [nil, Info(["encrypted": true, "kind": 15]), Info(["kind": 1, "folder": "requests"])] {
                let model = ChatControlsModel()
                model.value = info
                model.keep.muted["room"] = -1
                await model.mute("room", minutes: minutes, scope: .account)
                check(model.changes.isEmpty && model.keep.writes.isEmpty && model.keep.muted["room"] == -1, "Unreadable/unsupported account scope preserves all local settings")
            }
            let failed = ChatControlsModel()
            failed.keep.muted["room"] = -1
            failed.succeeds = false
            await failed.mute("room", minutes: minutes, scope: .account)
            check(failed.changes.count == 1 && failed.keep.muted["room"] == -1 && failed.keep.writes.isEmpty, "Refused server mute/unmute neither retries locally nor clears local mute")
        }
        for scope in ChatMuteScope.allCases {
            for minutes in [-1, Int.max] {
                let model = ChatControlsModel()
                await model.mute("room", minutes: minutes, scope: scope)
                check(model.reads == 0 && model.changes.isEmpty && model.keep.writes.isEmpty, "Invalid duration cannot overflow or mutate either scope")
            }
        }
    }

    private static func lifecycle() async {
        for scope in ChatMuteScope.allCases {
            for busy in [false, true] {
                let model = ChatControlsModel()
                model.account = busy ? "synthetic-owner" : nil
                model.accountBusy = busy
                await model.mute("room", minutes: 0, scope: scope)
                check(model.reads == 0 && model.changes.isEmpty && model.keep.writes.isEmpty, "No action at an account boundary")
            }
            let cancelled = ChatControlsModel()
            let task = Task { await cancelled.mute("room", minutes: 0, scope: scope) }
            task.cancel()
            await task.value
            check(cancelled.reads == 0 && cancelled.changes.isEmpty && cancelled.keep.writes.isEmpty, "Cancelled action does not mutate either scope")
        }
        for boundary in ["switch", "roundtrip", "busy", "offline", "cancel"] {
            let model = ChatControlsModel()
            model.keep.muted["room"] = -1
            model.beforeInfo = {
                switch boundary {
                case "switch": model.life += 1; model.account = "other-owner"
                case "roundtrip": model.life += 2
                case "busy": model.accountBusy = true
                case "offline": model.online = false
                default: withUnsafeCurrentTask { $0?.cancel() }
                }
            }
            await Task { await model.mute("room", minutes: 0, scope: .account) }.value
            check(model.reads == 1 && model.changes.isEmpty && model.keep.writes.isEmpty, "Revalidate account, connectivity and cancellation after suspended capability lookup: \(boundary)")
            check(model.keep.muted["room"] == -1, "A stale account unmute never clears local mute")
        }
    }
}
