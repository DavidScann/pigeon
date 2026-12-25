import SwiftUI

/// The signed-in account, its connection and the chat list.
@MainActor final class Model: ObservableObject {
    struct Pending: Identifiable, Equatable {
        enum State { case sending, unsure, failed }
        let id: Int, thread: String, text: String, encrypted: Bool
        var state = State.sending
    }

    @Published private(set) var account: String?
    @Published private(set) var chats: [Chat] = []
    @Published private(set) var loaded = false
    @Published private(set) var phase = "starting"
    @Published private(set) var encryption = "off"
    /// Facebook no longer accepts the saved session.
    @Published private(set) var expired = false
    /// Moves whenever something saved changed, so an open chat reads itself again.
    @Published private(set) var revision = 0
    @Published private(set) var pending: [Pending] = []

    private(set) var inbox = ""
    private var session: Int?
    private var watching: Task<Void, Never>?
    private var signature = ""
    private var failures = 0
    private var cursor: String?
    private var background = UIBackgroundTaskIdentifier.invalid

    init() {
        #if DEMO
        if ProcessInfo.processInfo.arguments.contains("-demo") {
            startDemo()
            return
        }
        #endif
        guard let cookies = Vault.read(.session) else { return }
        Task { await open(cookies) }
    }

    var online: Bool { phase == "live" }

    /// Nil when connected and nothing needs saying.
    var notice: String? {
        if expired { return "Facebook signed you out. Log out in Settings, then log in again." }
        switch phase {
        case "live": return nil
        case "disconnected", "failed", "stopped": return "Waiting to connect…"
        default: return "Connecting…"
        }
    }

    // MARK: Account

    /// True when the cookies are a finished sign-in and are saved.
    func signIn(_ cookies: String) async -> Bool {
        guard (try? await Engine.ask(["op": "account", "cookies": cookies])) != nil, Vault.save(.session, cookies) else { return false }
        await open(cookies)
        return account != nil
    }

    func signOut() async {
        watching?.cancel()
        if let session { _ = try? await Engine.ask(["op": "sign_out", "session": session]) }
        session = nil
        Vault.remove(.session)
        Vault.remove(.chatKey)
        if let account { try? FileManager.default.removeItem(at: Self.folder(account)) }
        account = nil
        (chats, pending, loaded, expired, phase, encryption, signature, failures) = ([], [], false, false, "starting", "off", "", 0)
    }

    private func open(_ cookies: String) async {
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
        account = id
        return true
    }

    private static func folder(_ account: String) -> URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("account-\(account)", isDirectory: true)
    }

    // MARK: Connection

    private func connect() async {
        guard session == nil, !expired, account != nil, let cookies = Vault.read(.session) else { return }
        var question: [String: Any] = ["op": "start", "cookies": cookies, "inbox": inbox, "send": true]
        if let key = Vault.chatKey() { question["key"] = key }
        guard let answer = try? await Engine.ask(question), let started = answer["session"] as? Int else { return }
        session = started
        phase = "starting"
        watching?.cancel()
        watching = Task { [weak self] in
            while !Task.isCancelled {
                await self?.look()
                try? await Task.sleep(nanoseconds: 700_000_000)
            }
        }
    }

    private func disconnect() {
        watching?.cancel()
        guard let session else { return }
        self.session = nil
        phase = "stopped"
        // Nothing hears about these any more.
        for index in pending.indices where pending[index].state == .sending { pending[index].state = .unsure }
        Task { _ = try? await Engine.ask(["op": "stop", "session": session]) }
    }

    private func look() async {
        guard let session, let status = (try? await Engine.ask(["op": "status", "session": session]))?["status"] as? [String: Any],
              session == self.session else { return }
        let sealed = status["e2ee"] as? [String: Any] ?? [:]
        let nowPhase = status["phase"] as? String ?? "failed", nowSealed = sealed["phase"] as? String ?? "off"
        if phase != nowPhase { phase = nowPhase }
        if encryption != nowSealed { encryption = nowSealed }
        if nowPhase == "live" { failures = 0 }
        settle(status["sends"], encrypted: false)
        settle(sealed["sends"], encrypted: true)
        let counters = ["changes", "directory", "messages", "threads", "history"].map { "\(status[$0] ?? 0)" }
            + ["saved", "edited", "unsent", "reacted", "sent"].map { "\(sealed[$0] ?? 0)" }
        let now = counters.joined(separator: ",")
        if now != signature {
            signature = now
            await reload()
        }
        if ["failed", "disconnected", "stopped"].contains(nowPhase) {
            disconnect()
            if status["permanent"] as? Bool == true { expired = true; return }
            failures += 1
            let wait = min(60, 2 << min(failures, 5))
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(wait) * 1_000_000_000)
                if UIApplication.shared.applicationState == .active { await self?.connect() }
            }
        }
    }

    /// iOS stops an app soon after it leaves the screen. Finish what is under way, then close properly.
    func moved(to scene: ScenePhase) {
        if scene == .active {
            endBackground()
            Task { await connect() }
        } else if scene == .background, session != nil, background == .invalid {
            background = UIApplication.shared.beginBackgroundTask { [weak self] in
                Task { @MainActor in self?.disconnect(); self?.endBackground() }
            }
            Task {
                try? await Task.sleep(nanoseconds: 20_000_000_000)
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

    /// Adds this device to the account for encrypted chats.
    func turnOnEncryption() async -> Bool {
        guard let session, let answer = try? await Engine.ask(["op": "register", "session": session]) else { return false }
        return answer["started"] as? Bool ?? false
    }

    // MARK: Reading

    private func reload() async {
        await readChats(keeping: max(chats.count, 40))
        revision += 1
    }

    private func readChats(keeping count: Int) async {
        guard let account else { return }
        var rows: [Chat] = [], next: String?
        repeat {
            var question: [String: Any] = ["op": "threads", "inbox": inbox, "account": account, "limit": 40]
            if let next { question["cursor"] = next }
            // There is no inbox before the first sync.
            guard let page = try? await Engine.ask(question) else { return }
            rows += (page["rows"] as? [[String: Any]] ?? []).map { Chat($0, me: account) }
            next = page["cursor"] as? String
        } while next != nil && rows.count < count
        var seen = Set<String>()
        rows = rows.filter { seen.insert($0.id).inserted }
        cursor = next
        loaded = true
        if rows != chats { chats = rows }
    }

    func moreChats(after chat: Chat) async {
        guard chat.id == chats.last?.id, cursor != nil else { return }
        await readChats(keeping: chats.count + 40)
    }

    func search(_ text: String) async -> [Chat] {
        guard let account, let page = try? await Engine.ask(["op": "threads", "inbox": inbox, "account": account, "query": text, "limit": 50]) else { return [] }
        return (page["rows"] as? [[String: Any]] ?? []).map { Chat($0, me: account) }
    }

    /// Newest first.
    func messages(_ thread: String, count: Int) async -> (rows: [Message], more: Bool)? {
        guard let account else { return nil }
        var rows: [Message] = [], next: String?
        repeat {
            var question: [String: Any] = ["op": "messages", "inbox": inbox, "account": account, "thread": thread, "limit": 60]
            if let next { question["cursor"] = next }
            guard let page = try? await Engine.ask(question) else { return nil }
            rows += (page["rows"] as? [[String: Any]] ?? []).map { Message($0, me: account) }
            next = page["cursor"] as? String
        } while next != nil && rows.count < count
        var seen = Set<String>()
        return (rows.filter { seen.insert($0.id).inserted }, next != nil)
    }

    func viewed(_ thread: String, _ message: String) async {
        guard let account else { return }
        let answer = try? await Engine.ask(["op": "viewed", "session": session ?? 0, "inbox": inbox, "account": account, "thread": thread, "message": message])
        if answer?["changed"] as? Bool == true { await readChats(keeping: max(chats.count, 40)) }
    }

    // MARK: Sending

    func sendKind(_ thread: String) async -> Int {
        guard let account, let answer = try? await Engine.ask(["op": "send_kind", "inbox": inbox, "account": account, "thread": thread]) else { return 0 }
        return answer["kind"] as? Int ?? 0
    }

    /// False when nothing was accepted, so the words stay in the box.
    func send(_ text: String, to chat: Chat, encrypted: Bool) async -> Bool {
        guard let session, let account, online,
              let answer = try? await Engine.ask(["op": "send_text", "session": session, "inbox": inbox, "account": account, "thread": chat.id, "text": text]),
              let request = answer["request"] as? Int else { return false }
        pending.append(Pending(id: request, thread: chat.id, text: text, encrypted: encrypted))
        return true
    }

    func forget(_ item: Pending) { pending.removeAll { $0.id == item.id } }

    private func settle(_ value: Any?, encrypted: Bool) {
        for row in value as? [[String: Any]] ?? [] {
            guard let request = row["request"] as? Int, let state = row["state"] as? String,
                  let index = pending.firstIndex(where: { $0.id == request && $0.encrypted == encrypted && $0.state == .sending }) else { continue }
            switch state {
            case "confirmed": pending.remove(at: index)
            case "unconfirmed": pending[index].state = .unsure
            case "failed", "rejected", "not_sent": pending[index].state = .failed
            default: break
            }
        }
    }

    #if DEMO
    /// A made-up inbox, for the pictures the build takes.
    private func startDemo() {
        Task {
            guard use("100000000000001") else { return }
            try? FileManager.default.removeItem(atPath: inbox)
            _ = try? await Engine.ask(["op": "demo", "inbox": inbox, "account": "100000000000001"])
            phase = "live"
            await reload()
        }
    }
    #endif
}
