import Network
import SwiftUI

/// The signed-in account, its connection and what is saved.
@MainActor final class Model: ObservableObject {
    static let shared = Model()

    typealias Active = InboxPresence
    enum Outcome { case done, partial, failed, unknown, gone, refused }

    @Published private(set) var account: String?
    @Published private(set) var savedAccounts: [AccountSummary] = []
    @Published private(set) var accountBusy = false
    @Published private(set) var accountStorageUnavailable = false
    @Published private(set) var sendingAllowed = false
    @Published private(set) var activitySharing = false
    var notificationPreviews: Bool { AccountPrivacy.previews(account) }
    private var actionRoutes = ActionRoutes()
    @Published var accountError: String?
    let calls = Calls()
    let restore = HistoryRestore()
    /// Capture before an await; late work must not update a later account, even on a round trip.
    var accountGeneration: Int { life }
    func isCurrentAccount(_ generation: Int) -> Bool { generation == life && account != nil && !accountBusy }
    /// The saved account is being opened, so there is nothing to show yet.
    @Published private(set) var opening = false
    @Published private(set) var name = ""
    @Published private(set) var username: String?
    @Published private(set) var chats: [Chat] = []
    @Published private(set) var requests = 0
    @Published private(set) var loaded = false
    @Published private(set) var inboxReadFailed = false
    private var inboxRead = UUID()
    private var inboxPaging: UUID?
    @Published private(set) var phase = "starting"
    @Published private(set) var encryption = "off"
    @Published private(set) var catalogReady = false
    @Published private(set) var historyReady = false
    /// Facebook no longer accepts the saved session.
    @Published private(set) var expired = false
    /// Moves whenever something saved changed, so an open screen reads itself again.
    @Published private(set) var revision = 0
    @Published private(set) var typing: [String: [String]] = [:]
    @Published private(set) var active: [String: Active] = [:]
    /// The way from the chat list to where one is.
    @Published var path: [Page] = []
    /// A group someone was invited to by a link, asked about before joining.
    @Published var invited: Invite?
    @Published var recipient: Person?
    @Published var incomingCompose = false
    var incomingLinkTask: Task<Void, Never>?
    /// Text and files offered by another app, awaiting explicit review.
    @Published var given: IncomingShare?
    var shareImport: Task<IncomingShare, Error>?
    var shareReady = false

    private func discardShare() {
        shareImport?.cancel()
        shareImport = nil
        given = nil
    }

    @Published private(set) var outbox = Outbox()
    @Published private(set) var faces = Faces()
    @Published private(set) var media = Media()
    @Published private(set) var keep = Keep()
    @Published private(set) var looks = Looks()
    @Published private(set) var player = VoicePlayer()

    private(set) var inbox = ""
    var session: Int? {
        #if DEMO
        if demoDiscovery { return 0 }
        #endif
        return accounts.session
    }
    /// The chat on screen.
    var open: String? {
        for case .chat(let spot) in path.reversed() { return spot.id }
        return nil
    }

    /// The app lock lies over everything.
    @Published var hidden = false { didSet {
        if oldValue != hidden {
            if hidden { cancelIncomingLink(); discardShare() }
            ChatShortcuts.privacyChanged()
            Notices.privacyChanged()
        }
    } }

    /// Only the foreground chat at the top of the navigation stack is visible.
    func shows(_ thread: String) -> Bool {
        guard !hidden, !accountBusy, UIApplication.shared.applicationState == .active, case .chat(let spot)? = path.last else { return false }
        return spot.id == thread
    }

    /// Back to the list the open chat was chosen from.
    func leaveChat() {
        if let at = path.firstIndex(where: { if case .chat = $0 { return true } else { return false } }) { path.removeSubrange(at...) }
    }

    private var watching: Task<Void, Never>?
    private var retrying: Task<Void, Never>?
    private var backgroundWork: Task<Void, Never>?
    private var requestsInFlight = 0
    private var observedSession: Int?
    private var signature = "", appearance = -1
    private var failures = 0, looksTaken = 0
    private var cursor: String?
    private var background = UIBackgroundTaskIdentifier.invalid
    private var registered = false
    private var changing = false
    /// Advances at every account boundary, including a failed switch that reopens the same account.
    private var life = 0
    private let network = NWPathMonitor()
    // Wait for NWPathMonitor's first sample before starting optional downloads.
    @Published private(set) var sparing = true
    private(set) var demo = false

    private init() {
        configureOutbox()
        faces.model = self
        media.model = self
        looks.model = self
        #if DEMO
        if ProcessInfo.processInfo.arguments.contains("-demo") { sparing = false; startDemo(); return }
        if ProcessInfo.processInfo.arguments.contains("-stranger") { startStranger(); return }
        #endif
        network.pathUpdateHandler = { [weak self] path in
            Task { @MainActor in
                self?.updateDataSaver(path)
                self?.calls.moved()
                if path.status == .satisfied { await self?.connect() }
            }
        }
        network.start(queue: .main)
        opening = true
        Task { await openSavedAccounts() }
    }

    var online: Bool { phase == "live" }

    private func configureOutbox() {
        actionRoutes = ActionRoutes()
        outbox.model = self
        outbox.actionRoute = { [weak self] thread in
            guard let self, self.account != nil, !self.accountBusy else { return nil }
            return self.actionRoutes[thread]
        }
        outbox.checkActionRoute = { [weak self] thread in
            guard let self else { return nil }
            do {
                let row = try await self.ask("info", in: thread)
                return ActionRoutes.route(Info(row))
            } catch let error as Engine.Refused where error.code == "gone" { return .unavailable }
            catch { return nil }
        }
        outbox.actionOnline = { [weak self] route in
            guard let self, self.account != nil, !self.accountBusy, !self.expired, self.online, self.session != nil else { return false }
            return route == .plain || route == .encrypted && self.encryption == "online"
        }
    }

    func updateDataSaver(_ path: NWPath? = nil) {
        guard !demo else { return }
        let path = path ?? network.currentPath
        let next = DataSaver.sparing(chosen: Choice.on(Choice.dataSaver), expensive: path.isExpensive, constrained: path.isConstrained)
        guard sparing != next else { return }
        sparing = next
        faces.changed()
        media.changed()
        looks.changed()
        if !next {
            let generation = life
            Task {
                guard isCurrentAccount(generation), !sparing else { return }
                await Notices.resumePhotoSaves(self)
            }
        }
    }

    /// Nil when connected and nothing needs saying.
    var notice: String? {
        if expired { return "Facebook signed you out. Open Switch account in Menu, then choose Log in again for this account." }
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
        guard let account, !accountBusy, !Task.isCancelled else { throw Engine.Refused(code: "no_account") }
        guard sendingAllowed || !Sending.requiresPermission(what, fields) else { throw Engine.Refused(code: "sending_off") }
        // A story or Note may check sharing just as the user turns it off. Never enqueue
        // a preference write on the concurrent bridge that could undo the later opt-out.
        if what == "activity" {
            guard let share = fields["share"] as? Bool, share == activitySharing, let session,
                  Self.applyActivity(share, session: session, account: account, inbox: inbox) else { throw Engine.Refused(code: "activity") }
            return ["ok": true]
        }
        if what == "story_seen" && (!activitySharing || !sendingAllowed) { throw Engine.Refused(code: "activity") }
        #if DEMO
        if demoDiscovery, let fixture = try Demo.read(what, fields, account: account) { return fixture }
        #endif
        let mine = life
        requestsInFlight += 1
        defer { requestsInFlight -= 1 }
        let answer = try await Engine.ask(["op": "chat", "session": session ?? 0, "inbox": inbox, "account": account, "thread": thread,
                                           "ask": [what: fields.compactMapValues { $0 }]], slow: slow)
        guard mine == life, !accountBusy, !Task.isCancelled else { throw Engine.Refused(code: "no_account") }
        if what == "info" {
            #if DEMO
            if demoDiscovery, thread == "101" { return answer.merging(["look": ["theme": 778]]) { _, fresh in fresh } }
            #endif
            actionRoutes.remember(Info(answer), in: thread, pending: outbox.pendingActions)
        }
        return answer
    }

    /// Use before consuming a draft or changing a reaction optimistically.
    func requireSending() -> Bool {
        guard sendingAllowed else { Toast.say(Sending.off); return false }
        return true
    }

    /// Persist first, then close the live Rust gate synchronously before another UI action can run.
    func setSending(_ allowed: Bool) {
        guard let account, !accountBusy else { return }
        Sending.set(allowed, account: account)
        sendingAllowed = allowed
        Notices.privacyChanged()
        guard let session else { return }
        guard Self.applySending(allowed, session: session, account: account, inbox: inbox) else {
            // A stale or unreadable bridge answer must not leave an older, permissive session alive.
            _ = Engine.now(["op": "stop", "session": session])
            Toast.say("The setting was saved. Reconnecting to apply it.")
            Task { await disconnect(); await connect() }
            return
        }
        if allowed { Task { await outbox.pump() } }
    }

    func setNotificationPreviews(_ enabled: Bool) {
        guard let account, !accountBusy else { return }
        objectWillChange.send()
        AccountPrivacy.setPreviews(enabled, account: account)
        Notices.privacyChanged()
    }

    func setActivitySharing(_ enabled: Bool) {
        guard let account, !accountBusy else { return }
        AccountPrivacy.setActivity(enabled, account: account)
        activitySharing = enabled
        guard let session, sendingAllowed || !enabled else { return }
        guard Self.applyActivity(enabled, session: session, account: account, inbox: inbox) else {
            _ = Engine.now(["op": "stop", "session": session])
            Toast.say("The setting was saved. Reconnecting to apply it.")
            let mine = life
            Task {
                guard mine == life, session == self.session else { return }
                await disconnect()
                if mine == life { await connect() }
            }
            return
        }
    }

    private static func applyActivity(_ enabled: Bool, session: Int, account: String, inbox: String) -> Bool {
        Engine.now(["op": "chat", "session": session, "inbox": inbox, "account": account,
                    "ask": ["activity": ["share": enabled]]])["ok"] as? Bool == true
    }

    private static func applySending(_ allowed: Bool, session: Int, account: String, inbox: String) -> Bool {
        if allowed {
            // The activity choice can change while sending is off. Stage the latest value before
            // opening the send gate, so an old share_activity flag never revives on re-enable.
            guard applyActivity(AccountPrivacy.sharesActivity(account), session: session, account: account, inbox: inbox) else { return false }
        }
        return Engine.now(["op": "chat", "session": session, "inbox": inbox, "account": account,
                           "ask": ["sending": ["allowed": allowed]]])["allowed"] as? Bool == allowed
    }

    // MARK: Account

    private lazy var accounts = AccountLifecycle(store: Vault.accounts, hooks: .init(
        identify: { cookies in
            let answer = try await Engine.ask(["op": "account", "cookies": cookies])
            guard let id = answer["account"] as? String, AccountStore.validID(id) else { throw AccountLifecycle.Failure.identity }
            return id
        },
        start: { entry in
            // A failed Keychain read must never silently replace the key of encrypted chats.
            let key = try Vault.chatKey(for: entry.id)
            let answer = try await Engine.ask(["op": "start", "cookies": entry.cookies,
                "inbox": Self.folder(entry.id).appendingPathComponent("inbox.sqlite").path, "send": false, "key": key])
            guard let session = answer["session"] as? Int, session > 0 else { throw AccountLifecycle.Failure.start }
            // The preference may have changed while the new session was starting. Nothing can
            // leave until its current choice has been applied, including on background reconnect.
            let allowed = Sending.allowed(entry.id)
            guard Self.applySending(allowed, session: session, account: entry.id,
                                    inbox: Self.folder(entry.id).appendingPathComponent("inbox.sqlite").path) else {
                _ = Engine.now(["op": "stop", "session": session])
                throw AccountLifecycle.Failure.start
            }
            return session
        },
        stop: { session, removing in
            _ = try await Engine.ask(["op": removing ? "sign_out" : "stop", "session": session], slow: removing)
        },
        prepare: { try Self.prepareFolder($0) },
        authorize: { [weak self] in
            guard let self, !self.hidden, UIApplication.shared.applicationState != .background else { return false }
            if Choice.on(Choice.lock), !(self.savedAccounts.isEmpty && self.account == nil) {
                guard await Lock.passed("Change accounts in Pigeon") else { return false }
            }
            return !self.hidden && UIApplication.shared.applicationState != .background
        },
        accessible: { [weak self] in self?.hidden == false && UIApplication.shared.applicationState != .background },
        pending: { [weak self] in
            guard let self else { return true }
            return self.changing || self.outbox.busy || self.requestsInFlight > 0 || self.calls.active
        },
        invalidate: { [weak self] in self?.invalidateAccount() },
        close: { [weak self] in self?.closeAccount() },
        open: { [weak self] entry in self?.openAccount(entry) },
        changed: { [weak self] in self?.accountsChanged() }
    ))

    private func accountsChanged() {
        if accountBusy != accounts.busy { accountBusy = accounts.busy }
        let saved = ((try? Vault.accounts.all) ?? []).map { AccountSummary(id: $0.id, name: $0.name) }
        if savedAccounts != saved { savedAccounts = saved }
        if observedSession != session {
            restore.reset()
            faces.changed()
            catalogReady = false
            historyReady = false
            observedSession = session
            phase = session == nil ? "stopped" : "starting"
            registered = false
            appearance = -1
        }
        ChatShortcuts.refresh(self)
    }

    func openSavedAccounts() async {
        guard !accountBusy else { return }
        opening = true
        defer { opening = false; ChatShortcuts.refresh(self) }
        do {
            if try Vault.needsMigration, let cookies = try Vault.legacy(.session) {
                let answer = try await Engine.ask(["op": "account", "cookies": cookies])
                guard let id = answer["account"] as? String else { throw AccountLifecycle.Failure.identity }
                try Vault.accounts.migrate(id, cookies: cookies, key: Vault.legacy(.chatKey))
                Vault.clearLegacy()
            }
            AccountPrivacy.migrate(activeAccount: try Vault.accounts.selected?.id)
            try accounts.restore()
            accountStorageUnavailable = false
            accountsChanged()
            if account != nil { await reload(); await connect() }
        } catch { accountStorageUnavailable = true; reportAccountError(error) }
    }

    /// Both the first login and Add account; an existing account retains its encryption key.
    func signIn(_ cookies: String, expectedAccount: String? = nil) async -> Bool {
        guard !accountStorageUnavailable else { return false }
        ChatShortcuts.accountChanged()
        Notices.accountChanged()
        do {
            try await accounts.signIn(cookies, expected: expectedAccount)
            await accountOpened()
            return true
        } catch { reportAccountError(error); await resumeWatching(); return false }
    }

    @discardableResult func switchAccount(_ id: String) async -> Bool {
        guard !accountStorageUnavailable else { return false }
        ChatShortcuts.accountChanged()
        Notices.accountChanged()
        do {
            try await accounts.select(id)
            await accountOpened()
            return true
        } catch { reportAccountError(error); await resumeWatching(); return false }
    }

    @discardableResult func removeAccount(_ id: String) async -> Bool {
        guard !accountStorageUnavailable else { return false }
        ChatShortcuts.accountChanged()
        Notices.accountChanged()
        do {
            try await accounts.remove(id)
            AccountPrivacy.remove(id)
            Sending.forget(id)
            ChatShortcuts.forget(id)
            // Remove the complete Keychain entry before deleting only this account's files.
            let folder = Self.folder(id)
            Keep.forget(folder)
            if FileManager.default.fileExists(atPath: folder.path) {
                do { try FileManager.default.removeItem(at: folder) } catch {
                    accountError = "The account was removed, but iOS couldn’t remove all of its local files."
                }
            }
            accountsChanged()
            return true
        } catch { reportAccountError(error); await resumeWatching(); return false }
    }

    /// Settings' existing Log out action removes only the current account.
    func signOut() async { if let account { _ = await removeAccount(account) } }

    private func reportAccountError(_ error: Error) {
        accountError = (error as? LocalizedError)?.errorDescription ?? "Couldn’t save this account change. Your other accounts and chats are still on this device."
    }

    private func invalidateAccount() {
        restore.reset()
        ChatShortcuts.accountChanged()
        cancelIncomingLink()
        discardShare()
        calls.stop()
        life += 1
        watching?.cancel(); watching = nil
        retrying?.cancel(); retrying = nil
        backgroundWork?.cancel(); backgroundWork = nil
        endBackground()
    }

    private func closeAccount() {
        keep.write()
        outbox.write()
        player.stop()
        outbox.close(); keep.close(); faces.close(); media.close(); looks.close()
        // A retired view or image task can only fill its retired cache object.
        outbox.model = nil; faces.model = nil; media.model = nil; looks.model = nil
        outbox = Outbox(); keep = Keep(); faces = Faces(); media = Media(); looks = Looks(); player = VoicePlayer()
        configureOutbox(); faces.model = self; media.model = self; looks.model = self
        account = nil
        sendingAllowed = false
        activitySharing = false
        inbox = ""
        inboxReadFailed = false
        inboxRead = UUID(); inboxPaging = nil
        (chats, loaded, expired, phase, encryption, signature, failures) = ([], false, false, "starting", "off", "", 0)
        (name, username, requests, typing, active, path, registered) = ("", nil, 0, [:], [:], [], false)
        recipient = nil
        (invited, cursor, appearance, looksTaken, lastChange) = (nil, nil, -1, 0, 0)
        revision += 1
    }

    private func openAccount(_ entry: AccountStore.Entry) {
        _ = use(entry.id, prepared: true)
        name = entry.name
    }

    private func accountOpened() async {
        accountsChanged()
        let mine = life
        await reload()
        guard mine == life else { return }
        await resumeWatching()
    }

    private func use(_ id: String, prepared: Bool = false) -> Bool {
        if !prepared { do { try Self.prepareFolder(id) } catch { return false } }
        let folder = Self.folder(id)
        sendingAllowed = Sending.allowed(id)
        activitySharing = AccountPrivacy.sharesActivity(id)
        inbox = folder.appendingPathComponent("inbox.sqlite").path
        keep.open(folder)
        faces.open(folder)
        looks.open(folder)
        media.open(folder)
        outbox.open(folder)
        account = id
        return true
    }

    private static func prepareFolder(_ id: String) throws {
        guard AccountStore.validID(id) else { throw AccountLifecycle.Failure.identity }
        var folder = Self.folder(id)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
            attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try folder.setResourceValues(values)
    }

    private static func folder(_ account: String) -> URL {
        #if DEMO
        if account == "100000000000001", ProcessInfo.processInfo.arguments.contains("-demo") { return demoFolder }
        #endif
        return FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("account-\(account)", isDirectory: true)
    }

    // MARK: Connection

    func connect() async {
        guard !demo, !accountBusy, session == nil, !expired, account != nil else { return }
        let mine = life
        do { try await accounts.connect() } catch {
            if mine == life { phase = "failed" }
            return
        }
        guard mine == life else { return }
        await resumeWatching()
    }

    private func resumeWatching() async {
        guard !accountBusy, let session, watching == nil || watching?.isCancelled == true else { return }
        let mine = life
        watching?.cancel()
        watching = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, mine == self.life, session == self.session else { return }
                await self.look()
                try? await Task.sleep(nanoseconds: self.outbox.busy ? 250_000_000 : 700_000_000)
            }
        }
    }

    private func disconnect() async {
        calls.stop()
        guard !accountBusy, !accounts.connecting else { return }
        watching?.cancel(); watching = nil
        do { try await accounts.disconnect() } catch { return }
        guard session == nil else { return }
        phase = "stopped"
        (typing, active) = ([:], [:])
        outbox.lost()
    }

    /// Tries now instead of after the wait.
    func hurry() async {
        guard !accountBusy, !Task.isCancelled else { return }
        failures = 0
        if session == nil { await connect() }
        await reload()
    }

    private func look() async {
        let mine = life
        guard !accountBusy, let session, let status = (try? await Engine.ask(["op": "status", "session": session]))?.row("status"),
              mine == life, !accountBusy, session == self.session, !Task.isCancelled else { return }
        calls.receive(status: status, model: self)
        let sealed = status.row("e2ee") ?? [:]
        let nowPhase = status.words("phase") ?? "failed", nowSealed = sealed.words("phase") ?? "off"
        if phase != nowPhase {
            phase = nowPhase
            if nowPhase == "live" { signature = ""; looksTaken = 0; faces.changed(); media.changed(); looks.changed() }
        }
        if catalogReady != status.flag("catalog_ready") { catalogReady = status.flag("catalog_ready") }
        if historyReady != status.flag("history_ready") { historyReady = status.flag("history_ready") }
        if encryption != nowSealed { encryption = nowSealed }
        if nowPhase == "live" {
            failures = 0
            // Encrypted chats are on without asking, as in Messenger: this device joins the account once.
            if nowSealed == "not_registered", !registered { registered = true; _ = await turnOnEncryption() }
            if historyReady && (nowSealed == "online" || restore.status?.stage == .working) {
                await restore.check(self, history: status.number("history"))
            }
        }
        guard mine == life, !accountBusy, session == self.session else { return }
        await outbox.settle(status.rows("sends") + sealed.rows("sends"))
        guard mine == life, !accountBusy, session == self.session else { return }
        let counters = ["changes", "directory", "messages", "threads", "history"].map { "\(status[$0] ?? 0)" }
            + ["saved", "edited", "unsent", "reacted", "sent"].map { "\(sealed[$0] ?? 0)" }
        let now = counters.joined(separator: ",")
        if now != signature {
            signature = now
            await reload()
        }
        guard mine == life, !accountBusy, session == self.session else { return }
        if status.number("appearance") != appearance {
            appearance = status.number("appearance")
            faces.changed()
            media.changed()
            looks.changed()
        }
        await outbox.pump()
        guard mine == life, !accountBusy, session == self.session else { return }
        await around(session)
        guard mine == life, !accountBusy, session == self.session else { return }
        if ["failed", "disconnected", "stopped"].contains(nowPhase) {
            await disconnect()
            guard mine == life else { return }
            if status.flag("permanent") { expired = true; ChatShortcuts.privacyChanged(); return }
            failures += 1
            let wait = min(60, 2 << min(failures, 5))
            retrying?.cancel()
            retrying = Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(wait) * 1_000_000_000)
                if !Task.isCancelled, self?.life == mine, UIApplication.shared.applicationState == .active { await self?.connect() }
            }
        }
    }

    /// Who types and who is active, and now and then what has run out.
    private func around(_ session: Int) async {
        let mine = life
        if looksTaken % 28 == 0 {
            await tellPresence()
            guard mine == life, !accountBusy, session == self.session else { return }
            if let swept = try? await ask("sweep"), swept.number("removed") > 0 { await reload() }
        }
        guard mine == life, !accountBusy, session == self.session else { return }
        looksTaken += 1
        guard online, let now = try? await ask("now"), session == self.session else { return }
        let typing = Dictionary(now.rows("typing").map { ($0.text("thread"), $0["names"] as? [String] ?? []) }) { $1 }
        if typing != self.typing { self.typing = typing }
        let active = Dictionary(now.rows("active").map { row in
            (row.text("id"), Active(until: row.date("until_ms"), last: row.number("last_ms") > 0 ? row.date("last_ms") : nil, person: row.words("person")))
        }) { $1 }
        let shown = Choice.on(Choice.seeActive, or: true) ? active : [:]
        if shown != self.active { self.active = shown }
        if now.flag("pin_refused") { Toast.say("Messenger didn’t take the pin.") }
    }

    func tellPresence() async {
        let on = Choice.on(Choice.seeActive, or: true)
        if !on { active = [:] }
        let threads = (open.map { [$0] } ?? []) + chats.prefix(40).map(\.id)
        _ = try? await ask("presence", ["enabled": on, "may_ask": on && online && !hidden && !sparing && UIApplication.shared.applicationState == .active, "threads": threads])
    }

    func isActive(_ id: String) -> Bool { (active[id]?.until ?? .distantPast) > Date() }

    /// iOS stops an app soon after it leaves the screen. Finish what is under way, then close properly.
    func moved(to scene: ScenePhase) {
        if scene == .active {
            backgroundWork?.cancel(); backgroundWork = nil
            endBackground()
            Notices.opened()
            Task { await connect() }
        } else if scene == .background {
            calls.backgrounded()
            keep.write()
            outbox.write()
            Notices.schedule()
            guard session != nil, background == .invalid, !inAudioCall else { return }
            let mine = life
            background = UIApplication.shared.beginBackgroundTask { [weak self] in
                Task { @MainActor in
                    guard let self, mine == self.life else { return }
                    if !self.inAudioCall { await self.disconnect() }
                    if mine == self.life { self.endBackground() }
                }
            }
            backgroundWork?.cancel()
            backgroundWork = Task {
                try? await Task.sleep(nanoseconds: 20_000_000_000)
                while !Task.isCancelled, mine == life, outbox.busy, UIApplication.shared.applicationState == .background, UIApplication.shared.backgroundTimeRemaining > 6 {
                    try? await Task.sleep(nanoseconds: 500_000_000)
                }
                guard !Task.isCancelled, mine == life, UIApplication.shared.applicationState == .background else { return }
                if !inAudioCall { await disconnect() }
                if mine == life { endBackground() }
            }
        }
    }

    private var inAudioCall: Bool { calls.current?.canControl == true }

    /// A connected call can keep the audio session running after the UI backgrounds.
    /// Once it ends, resume the normal background shutdown.
    func callEnded() {
        if UIApplication.shared.applicationState == .background { moved(to: .background) }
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
        guard account != nil, !accountBusy else { return }
        let mine = life
        await connect()
        for _ in 0..<40 where !Task.isCancelled && mine == life && !online { try? await Task.sleep(nanoseconds: 500_000_000) }
        for _ in 0..<8 where !Task.isCancelled && mine == life { try? await Task.sleep(nanoseconds: 500_000_000) }
        guard !Task.isCancelled, mine == life, !accountBusy else { return }
        await Notices.check(self)
        if mine == life, !inAudioCall, UIApplication.shared.applicationState != .active { await disconnect() }
    }

    /// From a notice, without opening the app: sends an answer, or with nil only marks the chat read.
    func answer(_ thread: String, _ text: String?, account expected: String) async {
        let held = UIApplication.shared.beginBackgroundTask()
        defer { UIApplication.shared.endBackgroundTask(held) }
        for _ in 0..<25 where account == nil { try? await Task.sleep(nanoseconds: 200_000_000) }
        guard let account, !accountBusy, expected == account else { return }
        let words = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard sendingAllowed else { if !words.isEmpty { await Notices.unsent(thread) }; return }
        guard Notices.mayAnswer(self) else { return }
        let mine = life
        await connect()
        guard isCurrentAccount(mine), !Task.isCancelled else { return }
        guard sendingAllowed else { if !words.isEmpty { await Notices.unsent(thread) }; return }
        guard Notices.mayAnswer(self) else { return }
        let item = Outbox.Item(thread: thread, text: words)
        if !words.isEmpty, !outbox.send(item) { await Notices.unsent(thread); return }
        for _ in 0..<40 where mine == life && !Task.isCancelled && sendingAllowed && !online { try? await Task.sleep(nanoseconds: 500_000_000) }
        guard mine == life, !accountBusy, !Task.isCancelled else { return }
        if sendingAllowed, let newest = await messagePage(thread, limit: 1)?.rows.first {
            await viewed(thread, newest.id) { self.sendingAllowed && self.isCurrentAccount(mine) && Notices.mayAnswer(self) }
        }
        func state() -> Outbox.State? { outbox.items.first { $0.id == item.id }?.state }
        for _ in 0..<40 where mine == life && !Task.isCancelled && sendingAllowed && (state() == .waiting || state() == .sending) { try? await Task.sleep(nanoseconds: 250_000_000) }
        guard mine == life, !accountBusy, !Task.isCancelled else { return }
        if let left = state(), left != .sent { await Notices.unsent(thread) }
        if mine == life, !inAudioCall, UIApplication.shared.applicationState == .background { await disconnect() }
    }

    /// Adds this device to the account for encrypted chats.
    func turnOnEncryption() async -> Bool {
        let mine = life
        requestsInFlight += 1
        defer { requestsInFlight -= 1 }
        guard !accountBusy, let session, let answer = try? await Engine.ask(["op": "register", "session": session]),
              mine == life, !accountBusy, session == self.session else { return false }
        return answer.flag("started")
    }

    /// A failed encrypted connection can outlive the failure while ordinary chats remain live.
    /// Never interrupt an active call or change to retry a read service.
    func reconnectEncryptedChats() async {
        guard account != nil, !accountBusy, !expired, !hidden, !demo, shareReady else { return }
        if online, encryption == "not_registered", historyReady {
            if !(await turnOnEncryption()) { Toast.say("Couldn’t enable encrypted chats. Try again when connected.") }
            return
        }
        if session != nil {
            guard !calls.active, !outbox.busy, !changing, requestsInFlight == 0, restore.status?.stage != .working else {
                Toast.say("Wait for the current call, upload or request to finish, then try again.")
                return
            }
            let mine = life
            await disconnect()
            guard isCurrentAccount(mine), !hidden, shareReady else { return }
        }
        await hurry()
    }

    func serverTheme(_ received: Int?, in thread: String) -> Int? {
        keep.serverTheme(received, in: thread)
    }

    // MARK: Reading

    func reload() async {
        guard let account, !accountBusy, !Task.isCancelled else { return }
        let mine = life
        await readChats(keeping: max(chats.count, 40))
        guard mine == life, !accountBusy, !Task.isCancelled else { return }
        if let me = try? await ask("me") {
            guard isCurrentAccount(mine), !Task.isCancelled else { return }
            if let found = me.words("name"), found != name { name = found }
            let handle = me.words("username")
            if username != handle { username = handle }
            // Sync is frequent. Avoid two synchronous Keychain reads and an app-wide
            // account refresh for each message when the saved name hasn't changed.
            let title = AccountStore.cleanName(name)
            if !title.isEmpty, let index = savedAccounts.firstIndex(where: { $0.id == account }),
               savedAccounts[index].name != title {
                do {
                    try Vault.accounts.name(account, title)
                    savedAccounts[index] = AccountSummary(id: account, name: title)
                } catch { /* Retry on a later sync. */ }
            }
        }
        let waiting = await rows(.requests)?.rows.filter(\.unread).count
        guard mine == life, !accountBusy, !Task.isCancelled else { return }
        if let waiting, requests != waiting { requests = waiting }
        revision += 1
        await Notices.check(self)
    }

    private func readChats(keeping count: Int) async {
        guard !Task.isCancelled else { return }
        let mine = life, ticket = UUID()
        inboxRead = ticket
        let result = await rows(.chats, count: count)
        guard inboxRead == ticket, isCurrentAccount(mine), !Task.isCancelled else { return }
        guard let page = result else {
            // A new account has no file before the first sync. Keep old rows on later failures.
            let failed = loaded || online || phase == "failed" || phase == "stopped"
            if inboxReadFailed != failed { inboxReadFailed = failed }
            return
        }
        if inboxReadFailed { inboxReadFailed = false }
        let changed = !loaded || page.rows != chats
        cursor = page.more
        if !loaded { loaded = true }
        if changed {
            chats = page.rows
            ChatShortcuts.refresh(self)
        }
    }

    func moreChats(after chat: Chat) async {
        guard chat.id == chats.last?.id, inboxPaging == nil, !Task.isCancelled else { return }
        let ticket = UUID(), mine = life, snapshot = inboxRead
        inboxPaging = ticket
        defer { if inboxPaging == ticket { inboxPaging = nil } }
        guard let cursor else {
            if online { _ = try? await ask("older_chats", ["shown_ms": Int(chat.at.timeIntervalSince1970 * 1000)]) }
            return
        }
        guard let account else { return }
        let result = await Self.chatPage(inbox: inbox, account: account, list: .chats, query: nil, cursor: cursor, limit: 40)
        guard isCurrentAccount(mine), !Task.isCancelled, inboxPaging == ticket,
              snapshot == inboxRead, self.cursor == cursor, chats.last?.id == chat.id else { return }
        guard let result else {
            // A removed anchor invalidates its cursor. One fresh snapshot can repair it.
            await readChats(keeping: chats.count + 40)
            return
        }
        var ids = Set(chats.map(\.id))
        let fresh = result.rows.filter { ids.insert($0.id).inserted }
        self.cursor = result.more
        if !fresh.isEmpty {
            chats.append(contentsOf: fresh)
            ChatShortcuts.refresh(self)
        }
    }

    func rows(_ list: Lists, count: Int = 40, query: String? = nil) async -> (rows: [Chat], more: String?)? {
        guard let account, !accountBusy, !Task.isCancelled else { return nil }
        let mine = life
        var rows: [Chat] = [], next: String?
        var seen = Set<String>(), cursors = Set<String>()
        repeat {
            let limit = min(100, max(1, count - rows.count))
            guard let page = await Self.chatPage(inbox: inbox, account: account, list: list, query: query, cursor: next, limit: limit),
                  isCurrentAccount(mine), !Task.isCancelled else { return nil }
            rows += page.rows.filter { seen.insert($0.id).inserted }
            next = page.more
            if let next, !cursors.insert(next).inserted { return nil }
        } while next != nil && rows.count < count
        return (rows, next)
    }

    // Decode bridge dictionaries on the cooperative executor. Only typed values come
    // back to the main actor, which rechecks the account before publishing anything.
    private nonisolated static func chatPage(inbox: String, account: String, list: Lists, query: String?,
                                             cursor: String?, limit: Int) async -> (rows: [Chat], more: String?)? {
        var question: Row = ["op": "threads", "inbox": inbox, "account": account, "list": list.rawValue, "limit": limit]
        if let cursor { question["cursor"] = cursor }
        if let query { question["query"] = query }
        guard !Task.isCancelled, let page = try? await Engine.ask(question), !Task.isCancelled,
              let batch = page["rows"] as? [Row], batch.count <= limit,
              batch.allSatisfy({ !$0.text("id").isEmpty }) else { return nil }
        let next = page.words("cursor")
        if let next, next == cursor || batch.isEmpty { return nil }
        return (batch.map { Chat($0, me: account) }, next)
    }

    /// One newest-first page. Cursors are opaque and bound to this thread's saved snapshot.
    func messagePage(_ thread: String, cursor: String? = nil, limit: Int = Spot.pageSize) async -> (rows: [Message], cursor: String?)? {
        guard let account, !accountBusy, !Task.isCancelled, (1...100).contains(limit) else { return nil }
        let mine = life
        let result = await Self.savedPage(inbox: inbox, account: account, thread: thread, cursor: cursor, limit: limit)
        guard isCurrentAccount(mine), !Task.isCancelled else { return nil }
        return result
    }

    private nonisolated static func savedPage(inbox: String, account: String, thread: String, cursor: String?,
                                              limit: Int) async -> (rows: [Message], cursor: String?)? {
        var question: Row = ["op": "messages", "inbox": inbox, "account": account, "thread": thread, "limit": limit]
        if let cursor { question["cursor"] = cursor }
        guard !Task.isCancelled, let page = try? await Engine.ask(question), !Task.isCancelled,
              let batch = page["rows"] as? [Row], batch.count <= limit,
              batch.allSatisfy({ $0.text("thread") == thread && !$0.text("id").isEmpty }) else { return nil }
        let next = page.words("cursor")
        if let next, next == cursor || batch.isEmpty { return nil }
        return (batch.map { Message($0, me: account) }, next)
    }

    func viewed(_ thread: String, _ message: String, allowed: () -> Bool = { true }) async {
        guard let account, !accountBusy, !Task.isCancelled, allowed() else { return }
        let mine = life
        requestsInFlight += 1
        defer { requestsInFlight -= 1 }
        let answer = try? await Engine.ask(["op": "viewed", "session": session ?? 0, "inbox": inbox, "account": account, "thread": thread, "message": message])
        guard mine == life, !accountBusy, !Task.isCancelled, allowed() else { return }
        let marked = (try? await ask("opened", in: thread))?.flag("changed") ?? false
        guard mine == life, !accountBusy, !Task.isCancelled else { return }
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
        guard account != nil, !accountBusy, !Task.isCancelled else { return }
        if case .chat(let current)? = path.last, current.id == spot.id && spot.jump == nil { return }
        path = [.chat(spot)]
    }

    func show(thread: String, jump: String? = nil, account expected: String? = nil) async {
        guard let account, !accountBusy, expected == nil || expected == account else { return }
        let mine = life
        let found = await spot(thread, jump: jump)
        guard mine == life, !accountBusy, !Task.isCancelled else { return }
        if let found { show(found) } else { Toast.say("This chat isn’t on this device yet.") }
    }

    /// A link to Messenger, from a message or typed in. False when it is not for this app.
    func follow(_ url: URL) -> Bool {
        guard let link = IncomingLink.parse(url.absoluteString) else { return false }
        return follow(link)
    }

    // MARK: Changing

    /// Asks for a change on the account and waits until Messenger settles it. Never repeated by itself.
    func change(_ what: String, _ fields: [String: Any?] = [:], in thread: String = "") async -> Outcome {
        guard account != nil, !accountBusy, !Task.isCancelled else { return .refused }
        guard requireSending() else { return .refused }
        guard !changing else { Toast.say("Still waiting for the last change."); return .refused }
        guard online else { Toast.say("Nothing was sent. You are offline."); return .refused }
        changing = true
        let mine = life
        defer { changing = false }
        guard let request = (try? await ask(what, fields, in: thread, slow: true))?["request"] as? Int else {
            guard mine == life, !Task.isCancelled else { return .refused }
            Toast.say("Nothing was sent. This change cannot be made right now.")
            return .refused
        }
        for _ in 0..<80 {
            try? await Task.sleep(nanoseconds: 400_000_000)
            guard mine == life, !accountBusy, !Task.isCancelled else { return .unknown }
            guard let state = (try? await ask("manage_state", ["request": request]))?.text("state") else { break }
            guard mine == life, !accountBusy, !Task.isCancelled else { return .unknown }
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
        let mine = life
        guard await change(what, fields, in: thread) == .done, mine == life, !Task.isCancelled else { return false }
        Toast.say(done)
        return true
    }

    func markUnread(_ chat: Chat) async {
        let mine = life
        _ = try? await ask("unread", ["unread": true], in: chat.id)
        guard mine == life, !Task.isCancelled else { return }
        await reload()
        if mine == life, online { _ = try? await ask("mark_unread", in: chat.id) }
    }

    func markRead(_ chat: Chat) async {
        let mine = life
        if let newest = await messagePage(chat.id, limit: 1)?.rows.first, mine == life { await viewed(chat.id, newest.id) }
        guard mine == life, !Task.isCancelled else { return }
        await reload()
    }

    func pin(_ thread: String, _ on: Bool) async {
        let mine = life
        if (try? await ask("pin_chat", ["pin": on], in: thread)) == nil { Toast.say("Couldn’t pin this chat.") }
        guard mine == life, !Task.isCancelled else { return }
        await reload()
    }

    /// Change only the chosen scope. `minutes` is nil until turned off, 0 to unmute.
    func mute(_ thread: String, minutes: Int?, scope: ChatMuteScope) async {
        guard account != nil, !accountBusy, !Task.isCancelled else { return }
        let mine = life
        let now = Date().timeIntervalSince1970
        let milliseconds = Int(now * 1000)
        guard minutes.map({ $0 >= 0 && $0 <= (Int.max - milliseconds) / 60_000 }) ?? true else { return }
        switch scope {
        case .account:
            guard online else { Toast.say("Connect to change mute on your account."); return }
            let info = await info(thread)
            guard mine == life, !accountBusy, !Task.isCancelled else { return }
            guard let info else { Toast.say("Account mute settings couldn’t be read."); return }
            guard info.mute else { Toast.say("Account mute isn’t available for this chat."); return }
            guard online else { Toast.say("Connect to change mute on your account."); return }
            let until = minutes.map { $0 == 0 ? 0 : milliseconds + $0 * 60_000 } ?? -1
            await change("mute", ["until_ms": until], in: thread, done: minutes == 0 ? "Unmuted on your account (all devices)" : "Muted on your account (all devices)")
        case .device:
            var until: Double? = -1
            if let minutes { until = minutes == 0 ? nil : now + Double(minutes) * 60 }
            keep.mute(thread, until: until)
            Notices.muteChanged()
            Toast.say(minutes == 0 ? "Unmuted on this device only" : "Muted on this device only")
        }
    }

    /// Deletes a chat after the person agreed.
    func delete(_ thread: String, encrypted: Bool) async {
        guard account != nil, !accountBusy, !Task.isCancelled else { return }
        let mine = life
        if encrypted {
            guard let told = try? await ask("delete_sealed", in: thread) else { Toast.say("Couldn’t delete this chat."); return }
            guard mine == life, !Task.isCancelled else { return }
            Toast.say(told.flag("told") ? "Chat deleted" : "Deleted from this device. Your other devices weren’t told.")
        } else {
            guard await change("delete_chat", in: thread, done: "Chat deleted") else { return }
        }
        guard mine == life, !Task.isCancelled else { return }
        if open == thread { leaveChat() }
        await reload()
    }

    #if DEMO
    private var demoDiscovery = false
    // Each UI test starts with its own inbox, drafts and outbox, even on a reused simulator.
    private static let demoFolder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)

    /// A made-up inbox, for the pictures the build takes.
    private func startDemo() {
        demo = true
        Task {
            // Defaults notify observers synchronously. Write them only after Model.init returns.
            let arguments = ProcessInfo.processInfo.arguments
            demoDiscovery = arguments.contains("-demo-discovery") || arguments.contains("restore")
            observedSession = session
            UserDefaults.standard.set(arguments.contains("-demo-tray"), forKey: "stories")
            AccountPrivacy.setActivity(true, account: "100000000000001")
            Sending.set(true, account: "100000000000001")
            guard use("100000000000001") else { return }
            _ = try? await Engine.ask(["op": "demo", "inbox": inbox, "account": "100000000000001",
                                       "long_history": arguments.contains("-demo-long-history")])
            phase = "live"
            encryption = "online"
            catalogReady = true
            historyReady = true
            typing = ["106": [""]]
            active = ["101": Active(until: .distantFuture, last: nil, person: "7"), "105": Active(until: .distantPast, last: Date().addingTimeInterval(-900), person: "12")]
            await reload()
            if demoDiscovery {
                Task {
                    while !Task.isCancelled && (self.restore.status == nil || self.restore.status?.stage == .working) {
                        await self.restore.check(self, history: 0)
                        try? await Task.sleep(nanoseconds: 200_000_000)
                    }
                }
            }
            if arguments.contains("-demo-call"), let chat = chats.first(where: { $0.id == "101" }) {
                calls.demoPresentation(self, chat: chat)
            }
            if arguments.contains("-share-text") {
                try? await ShareIntake.receive { try IncomingShare(text: "A link to review https://example.org", generation: $0) }
            } else if arguments.contains("-share-files") {
                try? await ShareIntake.receive { generation in
                    try IncomingShare(count: 2, generation: generation) { .bytes(Data("Example".utf8), "Document \($0 + 1).txt") }
                }
            }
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
        case "menu": path = [.menu]
        case "settings": path = [.menu, .settings]
        case "restore": path = [.menu, .restore]
        default: break
        }
    }
    #endif
}

/// The screens one can be on.
enum Page: Hashable {
    case chat(Spot), details(Spot), media(Spot), pins(Spot), members(Spot), search(Spot, query: String = "")
    case menu, list(Lists), settings, restore, people(PeopleList), keys(Spot), person(String, String)
}

struct Invite: Identifiable, Hashable { let id: String }

enum PeopleList: String, Hashable { case blocked, restricted }
