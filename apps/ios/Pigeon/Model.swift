import Network
import SwiftUI

/// The signed-in account, its connection and what is saved.
@MainActor final class Model: ObservableObject {
    static let shared = Model()

    struct Active: Equatable { let until: Date; let last: Date? }
    enum Outcome { case done, partial, failed, unknown, gone, refused }

    @Published private(set) var account: String?
    /// The saved account is being opened, so there is nothing to show yet.
    @Published private(set) var opening = false
    @Published private(set) var name = ""
    @Published private(set) var username: String?
    @Published private(set) var chats: [Chat] = []
    @Published private(set) var requests = 0
    @Published private(set) var loaded = false
    @Published private(set) var phase = "starting"
    @Published private(set) var encryption = "off"
    /// Facebook no longer accepts the saved session.
    @Published private(set) var expired = false
    /// Moves whenever something saved changed, so an open screen reads itself again.
    @Published private(set) var revision = 0
    @Published private(set) var typing: [String: [String]] = [:]
    @Published private(set) var active: [String: Active] = [:]
    /// The way from the chat list to where one is.
    @Published var path: [Page] = []
    @Published var menu: [Page] = []
    /// A group someone was invited to by a link, asked about before joining.
    @Published var invited: Invite?
    @Published var tab = 0
    /// Files another app gave this one, to be sent on.
    @Published var given: [URL] = []

    let outbox = Outbox(), faces = Faces(), media = Media(), keep = Keep(), looks = Looks(), player = VoicePlayer()

    private(set) var inbox = ""
    private(set) var session: Int?
    /// The chat on screen.
    var open: String? {
        for case .chat(let spot) in way.reversed() { return spot.id }
        return nil
    }

    /// The app lock lies over everything.
    @Published var hidden = false

    /// Whether this chat is on screen, and not under its details, on the other tab or behind the lock.
    func shows(_ thread: String) -> Bool {
        guard !hidden, UIApplication.shared.applicationState == .active, case .chat(let spot)? = way.last else { return false }
        return spot.id == thread
    }

    /// The way of the tab on screen.
    var way: [Page] {
        get { tab == 1 ? menu : path }
        set { if tab == 1 { menu = newValue } else { path = newValue } }
    }

    /// Back to the list the open chat was chosen from.
    func leaveChat() {
        if let at = way.firstIndex(where: { if case .chat = $0 { return true } else { return false } }) { way.removeSubrange(at...) }
    }

    private var watching: Task<Void, Never>?
    private var signature = "", appearance = -1
    private var failures = 0, looksTaken = 0
    private var cursor: String?
    private var background = UIBackgroundTaskIdentifier.invalid
    private var registered = false
    private var changing = false
    /// Counts the sign-outs. What was asked before one is not for the account after it.
    private var life = 0
    private let network = NWPathMonitor()
    private(set) var metered = false
    private(set) var demo = false

    private init() {
        outbox.model = self
        faces.model = self
        media.model = self
        looks.model = self
        #if DEMO
        if ProcessInfo.processInfo.arguments.contains("-demo") { startDemo(); return }
        if ProcessInfo.processInfo.arguments.contains("-stranger") { startStranger(); return }
        #endif
        network.pathUpdateHandler = { [weak self] path in
            Task { @MainActor in
                self?.metered = path.isExpensive || path.isConstrained
                if path.status == .satisfied { await self?.connect() }
            }
        }
        network.start(queue: .main)
        guard let cookies = Vault.read(.session) else { return }
        opening = true
        Task { await start(cookies); opening = false }
    }

    var online: Bool { phase == "live" }
    var sparing: Bool { metered && Choice.on(Choice.dataSaver) }

    /// Nil when connected and nothing needs saying.
    var notice: String? {
        if expired { return "Facebook signed you out. Log out in Settings, then log in again." }
        switch phase {
        case "live": return nil
        case "disconnected", "failed", "stopped": return "Waiting to connect…"
        default: return "Connecting…"
        }
    }

    // MARK: Asking

    /// One question about a chat, the people, the files or the settings.
    @discardableResult
    func ask(_ what: String, _ fields: [String: Any?] = [:], in thread: String = "", slow: Bool = false) async throws -> Row {
        guard let account else { throw Engine.Refused(code: "no_account") }
        let mine = life
        let answer = try await Engine.ask(["op": "chat", "session": session ?? 0, "inbox": inbox, "account": account, "thread": thread,
                                           "ask": [what: fields.compactMapValues { $0 }]], slow: slow)
        guard mine == life else { throw Engine.Refused(code: "no_account") }
        return answer
    }

    // MARK: Account

    /// True when the cookies are a finished sign-in and are saved.
    func signIn(_ cookies: String) async -> Bool {
        guard (try? await Engine.ask(["op": "account", "cookies": cookies])) != nil, Vault.save(.session, cookies) else { return false }
        await start(cookies)
        return account != nil
    }

    func signOut() async {
        life += 1
        watching?.cancel()
        if let session { _ = try? await Engine.ask(["op": "sign_out", "session": session], slow: true) }
        life += 1
        session = nil
        Vault.remove(.session)
        Vault.remove(.chatKey)
        player.stop()
        outbox.close()
        keep.close()
        faces.close()
        media.close()
        looks.close()
        Notices.clear()
        if let account { try? FileManager.default.removeItem(at: Self.folder(account)) }
        account = nil
        (chats, loaded, expired, phase, encryption, signature, failures) = ([], false, false, "starting", "off", "", 0)
        (name, username, requests, typing, active, path, menu, tab, registered) = ("", nil, 0, [:], [:], [], [], 0, false)
    }

    private func start(_ cookies: String) async {
        guard let answer = try? await Engine.ask(["op": "account", "cookies": cookies]), let id = answer["account"] as? String else { return }
        guard use(id) else { return }
        await reload()
        await connect()
    }

    private func use(_ id: String) -> Bool {
        var folder = Self.folder(id)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
                attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try folder.setResourceValues(values)
        } catch { return false }
        inbox = folder.appendingPathComponent("inbox.sqlite").path
        keep.open(folder)
        faces.open(folder)
        looks.open(folder)
        media.open(folder)
        outbox.open(folder)
        account = id
        return true
    }

    private static func folder(_ account: String) -> URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("account-\(account)", isDirectory: true)
    }

    // MARK: Connection

    func connect() async {
        guard !demo, session == nil, !expired, account != nil, let cookies = Vault.read(.session) else { return }
        var question: Row = ["op": "start", "cookies": cookies, "inbox": inbox, "send": true]
        if let key = Vault.chatKey() { question["key"] = key }
        let mine = life
        guard let answer = try? await Engine.ask(question), let started = answer["session"] as? Int else { return }
        // Signed out meanwhile, or another one was quicker.
        guard session == nil, mine == life else { _ = try? await Engine.ask(["op": "stop", "session": started]); return }
        session = started
        phase = "starting"
        registered = false
        appearance = -1
        _ = try? await ask("activity", ["share": Choice.on(Choice.receipts, or: true)])
        watching?.cancel()
        watching = Task { [weak self] in
            while !Task.isCancelled {
                await self?.look()
                try? await Task.sleep(nanoseconds: self?.outbox.busy == true ? 250_000_000 : 700_000_000)
            }
        }
    }

    private func disconnect() {
        watching?.cancel()
        guard let session else { return }
        self.session = nil
        phase = "stopped"
        (typing, active) = ([:], [:])
        outbox.lost()
        Task { _ = try? await Engine.ask(["op": "stop", "session": session]) }
    }

    /// Tries now instead of after the wait.
    func hurry() async {
        failures = 0
        if session == nil { await connect() }
        await reload()
    }

    private func look() async {
        guard let session, let status = (try? await Engine.ask(["op": "status", "session": session]))?.row("status"), session == self.session else { return }
        let sealed = status.row("e2ee") ?? [:]
        let nowPhase = status.words("phase") ?? "failed", nowSealed = sealed.words("phase") ?? "off"
        if phase != nowPhase {
            phase = nowPhase
            if nowPhase == "live" { looksTaken = 0 }
        }
        if encryption != nowSealed { encryption = nowSealed }
        if nowPhase == "live" {
            failures = 0
            // Encrypted chats are on without asking, as in Messenger: this device joins the account once.
            if nowSealed == "not_registered", !registered { registered = true; _ = await turnOnEncryption() }
        }
        await outbox.settle(status.rows("sends") + sealed.rows("sends"))
        let counters = ["changes", "directory", "messages", "threads", "history"].map { "\(status[$0] ?? 0)" }
            + ["saved", "edited", "unsent", "reacted", "sent"].map { "\(sealed[$0] ?? 0)" }
        let now = counters.joined(separator: ",")
        if now != signature {
            signature = now
            await reload()
        }
        if status.number("appearance") != appearance {
            appearance = status.number("appearance")
            faces.changed()
            media.changed()
        }
        await outbox.pump()
        await around(session)
        if ["failed", "disconnected", "stopped"].contains(nowPhase) {
            disconnect()
            if status.flag("permanent") { expired = true; return }
            failures += 1
            let wait = min(60, 2 << min(failures, 5))
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(wait) * 1_000_000_000)
                if UIApplication.shared.applicationState == .active { await self?.connect() }
            }
        }
    }

    /// Who types and who is active, and now and then what has run out.
    private func around(_ session: Int) async {
        if looksTaken % 28 == 0 {
            await tellPresence()
            if let swept = try? await ask("sweep"), swept.number("removed") > 0 { await reload() }
        }
        looksTaken += 1
        guard online, let now = try? await ask("now"), session == self.session else { return }
        let typing = Dictionary(now.rows("typing").map { ($0.text("thread"), $0["names"] as? [String] ?? []) }) { $1 }
        if typing != self.typing { self.typing = typing }
        let active = Dictionary(now.rows("active").map { row in
            (row.text("id"), Active(until: row.date("until_ms"), last: row.number("last_ms") > 0 ? row.date("last_ms") : nil))
        }) { $1 }
        if active != self.active { self.active = active }
        if now.flag("pin_refused") { Toast.say("Messenger didn’t take the pin.") }
    }

    func tellPresence() async {
        let on = Choice.on(Choice.seeActive, or: true)
        let threads = (open.map { [$0] } ?? []) + chats.prefix(40).map(\.id)
        _ = try? await ask("presence", ["enabled": on, "may_ask": on && online && !sparing && UIApplication.shared.applicationState == .active, "threads": threads])
    }

    func isActive(_ id: String) -> Bool { (active[id]?.until ?? .distantPast) > Date() }

    /// iOS stops an app soon after it leaves the screen. Finish what is under way, then close properly.
    func moved(to scene: ScenePhase) {
        if scene == .active {
            endBackground()
            Notices.opened()
            Task { await connect() }
        } else if scene == .background {
            keep.write()
            outbox.write()
            Notices.schedule()
            guard session != nil, background == .invalid else { return }
            background = UIApplication.shared.beginBackgroundTask { [weak self] in
                Task { @MainActor in self?.disconnect(); self?.endBackground() }
            }
            Task {
                try? await Task.sleep(nanoseconds: 20_000_000_000)
                while outbox.busy, UIApplication.shared.applicationState == .background, UIApplication.shared.backgroundTimeRemaining > 6 {
                    try? await Task.sleep(nanoseconds: 500_000_000)
                }
                guard UIApplication.shared.applicationState == .background else { return }
                disconnect()
                endBackground()
            }
        }
    }

    private func endBackground() {
        guard background != .invalid else { return }
        UIApplication.shared.endBackgroundTask(background)
        background = .invalid
    }

    /// iOS lets the app look for new messages now and then, for a few seconds.
    func refresh() async {
        Notices.schedule()
        guard UIApplication.shared.applicationState != .active, Vault.read(.session) != nil else { return }
        for _ in 0..<10 where account == nil { try? await Task.sleep(nanoseconds: 200_000_000) }
        await connect()
        for _ in 0..<40 where !Task.isCancelled && !online { try? await Task.sleep(nanoseconds: 500_000_000) }
        for _ in 0..<8 where !Task.isCancelled { try? await Task.sleep(nanoseconds: 500_000_000) }
        await Notices.check(self)
        if UIApplication.shared.applicationState != .active { disconnect() }
    }

    /// From a notice, without opening the app: sends an answer, or with nil only marks the chat read.
    func answer(_ thread: String, _ text: String?) async {
        let held = UIApplication.shared.beginBackgroundTask()
        defer { UIApplication.shared.endBackgroundTask(held) }
        for _ in 0..<25 where account == nil { try? await Task.sleep(nanoseconds: 200_000_000) }
        await connect()
        let words = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let item = Outbox.Item(thread: thread, text: words)
        if !words.isEmpty { outbox.send(item) }
        for _ in 0..<40 where !online { try? await Task.sleep(nanoseconds: 500_000_000) }
        if let newest = await messages(thread, count: 1)?.rows.first { await viewed(thread, newest.id) }
        func state() -> Outbox.State? { outbox.items.first { $0.id == item.id }?.state }
        for _ in 0..<40 where state() == .waiting || state() == .sending { try? await Task.sleep(nanoseconds: 250_000_000) }
        if let left = state(), left != .sent { await Notices.unsent(thread) }
        if UIApplication.shared.applicationState == .background { disconnect() }
    }

    /// Adds this device to the account for encrypted chats.
    func turnOnEncryption() async -> Bool {
        guard let session, let answer = try? await Engine.ask(["op": "register", "session": session]) else { return false }
        return answer.flag("started")
    }

    // MARK: Reading

    func reload() async {
        await readChats(keeping: max(chats.count, 40))
        if let me = try? await ask("me") {
            if let found = me.words("name"), found != name { name = found }
            username = me.words("username")
        }
        let waiting = await rows(.requests)?.rows.filter(\.unread).count ?? 0
        if requests != waiting { requests = waiting }
        revision += 1
        await Notices.check(self)
    }

    private func readChats(keeping count: Int) async {
        // There is no inbox before the first sync.
        guard let page = await rows(.chats, count: count), account != nil else { return }
        cursor = page.more
        loaded = true
        if page.rows != chats { chats = page.rows }
    }

    func moreChats(after chat: Chat) async {
        guard chat.id == chats.last?.id else { return }
        if cursor != nil { await readChats(keeping: chats.count + 40) } else if online {
            _ = try? await ask("older_chats", ["shown_ms": Int(chat.at.timeIntervalSince1970 * 1000)])
        }
    }

    func rows(_ list: Lists, count: Int = 40, query: String? = nil) async -> (rows: [Chat], more: String?)? {
        guard let account else { return nil }
        let mine = life
        var rows: [Chat] = [], next: String?
        repeat {
            var question: Row = ["op": "threads", "inbox": inbox, "account": account, "list": list.rawValue, "limit": 40]
            if let next { question["cursor"] = next }
            if let query { question["query"] = query }
            guard let page = try? await Engine.ask(question), mine == life else { return nil }
            rows += page.rows("rows").map { Chat($0, me: account) }
            next = page["cursor"] as? String
        } while next != nil && rows.count < count
        var seen = Set<String>()
        return (rows.filter { seen.insert($0.id).inserted }, next)
    }

    /// Newest first.
    func messages(_ thread: String, count: Int) async -> (rows: [Message], more: Bool)? {
        guard let account else { return nil }
        let mine = life
        var rows: [Message] = [], next: String?
        repeat {
            var question: Row = ["op": "messages", "inbox": inbox, "account": account, "thread": thread, "limit": min(100, max(20, count - rows.count))]
            if let next { question["cursor"] = next }
            guard let page = try? await Engine.ask(question), mine == life else { return nil }
            rows += page.rows("rows").map { Message($0, me: account) }
            next = page["cursor"] as? String
        } while next != nil && rows.count < count
        var seen = Set<String>()
        return (rows.filter { seen.insert($0.id).inserted }, next != nil)
    }

    func viewed(_ thread: String, _ message: String) async {
        guard let account else { return }
        let answer = try? await Engine.ask(["op": "viewed", "session": session ?? 0, "inbox": inbox, "account": account, "thread": thread, "message": message])
        let marked = (try? await ask("opened", in: thread))?.flag("changed") ?? false
        if answer?.flag("changed") == true || marked { await readChats(keeping: max(chats.count, 40)) }
    }

    func info(_ thread: String) async -> Info? { (try? await ask("info", in: thread)).map(Info.init) }

    /// A chat known only by its number.
    func spot(_ thread: String, jump: String? = nil) async -> Spot? {
        if let chat = chats.first(where: { $0.id == thread }) { var spot = chat.spot; spot.jump = jump; return spot }
        guard let info = await info(thread) else { return nil }
        return Spot(id: thread, name: info.title, encrypted: info.encrypted, group: info.group, jump: jump)
    }

    /// Shows a chat from wherever one is.
    func show(_ spot: Spot) {
        tab = 0
        if open == spot.id && spot.jump == nil { return }
        path = [.chat(spot)]
    }

    func show(thread: String, jump: String? = nil) async {
        if let spot = await spot(thread, jump: jump) { show(spot) } else { Toast.say("This chat isn’t on this device yet.") }
    }

    /// A link to Messenger, from a message or typed in. False when it is not for this app.
    func follow(_ url: URL) -> Bool {
        guard let host = url.host?.lowercased(), url.scheme == "https" || url.scheme == "http" else { return false }
        let parts = url.path.split(separator: "/").map(String.init)
        let messenger = ["messenger.com", "www.messenger.com"].contains(host)
        guard host == "m.me" || messenger else { return false }
        if parts.count == 2, parts[0] == "j" { invited = Invite(id: parts[1]); return true }
        guard let name = host == "m.me" && parts.count == 1 ? parts[0] : messenger && parts.count >= 2 && parts[0] == "t" ? parts[1] : nil else { return false }
        Task {
            let digits = name.allSatisfy { $0.isASCII && $0.isNumber }
            if digits, chats.contains(where: { $0.id == name }) { await show(thread: name); return }
            let found = try? await (digits ? ask("chat_with", ["person": name]) : ask("username_chat", ["username": name]))
            if let thread = found?.words("thread") { await show(thread: thread) } else { await UIApplication.shared.open(url) }
        }
        return true
    }

    // MARK: Changing

    /// Asks for a change on the account and waits until Messenger settles it. Never repeated by itself.
    func change(_ what: String, _ fields: [String: Any?] = [:], in thread: String = "") async -> Outcome {
        guard !changing else { Toast.say("Still waiting for the last change."); return .refused }
        guard online else { Toast.say("Nothing was sent. You are offline."); return .refused }
        changing = true
        defer { changing = false }
        guard let request = (try? await ask(what, fields, in: thread, slow: true))?["request"] as? Int else {
            Toast.say("Nothing was sent. This change cannot be made right now.")
            return .refused
        }
        for _ in 0..<80 {
            try? await Task.sleep(nanoseconds: 400_000_000)
            guard let state = (try? await ask("manage_state", ["request": request]))?.text("state") else { break }
            switch state {
            case "queued", "sent": continue
            case "done": lastChange = request; await reload(); return .done
            case "partial": lastChange = request; await reload(); return .partial
            case "failed": Toast.say("Failed. The change was not made."); return .failed
            case "gone": await reload(); Toast.say("Messenger said this chat was removed, not moved."); return .gone
            default: Toast.say("Messenger has not confirmed this change. It may or may not have happened."); return .unknown
            }
        }
        Toast.say("Messenger has not confirmed this change. It may or may not have happened.")
        return .unknown
    }

    private(set) var lastChange = 0

    /// One change, with what to say when it worked.
    @discardableResult
    func change(_ what: String, _ fields: [String: Any?] = [:], in thread: String, done: String) async -> Bool {
        guard await change(what, fields, in: thread) == .done else { return false }
        Toast.say(done)
        return true
    }

    func markUnread(_ chat: Chat) async {
        _ = try? await ask("unread", ["unread": true], in: chat.id)
        await reload()
        if online { _ = try? await ask("mark_unread", in: chat.id) }
    }

    func markRead(_ chat: Chat) async {
        if let newest = await messages(chat.id, count: 1)?.rows.first { await viewed(chat.id, newest.id) }
        await reload()
    }

    func pin(_ thread: String, _ on: Bool) async {
        if (try? await ask("pin_chat", ["pin": on], in: thread)) == nil { Toast.say("Couldn’t pin this chat.") }
        await reload()
    }

    /// On the account where it can, else on this device. `minutes` is nil until turned off, 0 for not at all.
    func mute(_ thread: String, minutes: Int?) async {
        let now = Date().timeIntervalSince1970
        let info = await info(thread)
        if info?.mute == true, online {
            let until = minutes.map { $0 == 0 ? 0 : Int(now * 1000) + $0 * 60_000 } ?? -1
            if minutes == 0 { keep.mute(thread, until: nil) }
            await change("mute", ["until_ms": until], in: thread, done: minutes == 0 ? "Unmuted" : "Muted")
        } else {
            var until: Double? = -1
            if let minutes { until = minutes == 0 ? nil : now + Double(minutes) * 60 }
            keep.mute(thread, until: until)
            Toast.say(minutes == 0 ? "Unmuted" : "Muted on this device")
        }
    }

    /// Deletes a chat after the person agreed.
    func delete(_ thread: String, encrypted: Bool) async {
        if encrypted {
            guard let told = try? await ask("delete_sealed", in: thread) else { Toast.say("Couldn’t delete this chat."); return }
            Toast.say(told.flag("told") ? "Chat deleted" : "Deleted from this device. Your other devices weren’t told.")
        } else {
            guard await change("delete_chat", in: thread, done: "Chat deleted") else { return }
        }
        if open == thread { leaveChat() }
        await reload()
    }

    #if DEMO
    /// A made-up inbox, for the pictures the build takes.
    private func startDemo() {
        demo = true
        Task {
            guard use("100000000000001") else { return }
            try? FileManager.default.removeItem(atPath: inbox)
            _ = try? await Engine.ask(["op": "demo", "inbox": inbox, "account": "100000000000001"])
            phase = "live"
            encryption = "online"
            typing = ["106": [""]]
            active = ["101": Active(until: .distantFuture, last: nil), "105": Active(until: .distantPast, last: Date().addingTimeInterval(-900))]
            await reload()
            let arguments = ProcessInfo.processInfo.arguments
            if let at = arguments.firstIndex(of: "-page"), arguments.count > at + 1 { await showDemo(arguments[at + 1]) }
        }
    }

    /// Whether the engine reaches Facebook from iOS: a login nobody has must be turned away, not time out.
    private func startStranger() {
        demo = true
        Task {
            let inbox = FileManager.default.temporaryDirectory.appendingPathComponent("stranger.sqlite").path
            guard let started = (try? await Engine.ask(["op": "start", "cookies": "c_user=1; xs=0; datr=0", "inbox": inbox, "send": false]))?["session"] as? Int else { Toast.say("Answer: not started"); return }
            for _ in 0..<80 {
                try? await Task.sleep(nanoseconds: 500_000_000)
                let status = (try? await Engine.ask(["op": "status", "session": started]))?.row("status")
                if let error = status?.words("error") {
                    for _ in 0..<5 { Toast.say("Answer: " + error); try? await Task.sleep(nanoseconds: 2_000_000_000) }
                    break
                }
            }
            _ = try? await Engine.ask(["op": "stop", "session": started])
        }
    }

    private func showDemo(_ page: String) async {
        guard let one = await spot("101"), let group = await spot("102") else { return }
        switch page {
        case "chat": path = [.chat(one)]
        case "group": path = [.chat(group)]
        case "details": path = [.chat(group), .details(group)]
        case "person": path = [.chat(one), .details(one)]
        case "request": path = [.list(.requests)]
        case "menu": tab = 1
        case "settings": path = []; tab = 1; menu = [.settings]
        case "restore": tab = 1; menu = [.settings, .restore]
        default: break
        }
    }
    #endif
}

/// The screens one can be on.
enum Page: Hashable {
    case chat(Spot), details(Spot), media(Spot), pins(Spot), members(Spot), search(Spot)
    case list(Lists), settings, restore, people(PeopleList), keys(Spot), person(String, String)
}

struct Invite: Identifiable, Hashable { let id: String }

enum PeopleList: String, Hashable { case blocked, restricted }
