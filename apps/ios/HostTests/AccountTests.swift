import Foundation

/// No platform Keychain, Rust bridge, credentials or user files are used by these tests.
@main struct AccountTests {
    @MainActor static var checks = 0
    enum TestError: Error { case injected, failed(String) }

    @MainActor static func check(_ condition: @autoclosure () throws -> Bool, _ label: String) throws {
        guard try condition() else { throw TestError.failed(label) }
        checks += 1
    }

    @MainActor static func refuses(_ label: String, _ operation: () async throws -> Void) async throws {
        do { try await operation() } catch { checks += 1; return }
        throw TestError.failed(label)
    }

    @MainActor final class Memory {
        var data: Data?
        var failWrite = false
        var failRead = false
        var writes = 0
        lazy var store = AccountStore(storage: .init(read: { [unowned self] in
            if self.failRead { throw TestError.injected }
            return self.data
        }, write: { [unowned self] data in
            self.writes += 1
            if self.failWrite { throw TestError.injected }
            self.data = data
        }))
    }

    @MainActor final class Fixture {
        let memory = Memory()
        var log: [String] = []
        var live = Set<Int>()
        var highWater = 0
        var next = 0
        var denied = false, inaccessible = false, pending = false
        var badFolder: String?
        var failedStarts: [String: Int] = [:]
        var failedStops = Set<Int>()
        var failSelection = false
        var failReadAfterIdentify = false
        var epoch = 0
        var opened: String?
        var secretFor: [String: String] = [:]
        var stopWait: CheckedContinuation<Void, Never>?
        var holdStop = false
        var startWait: CheckedContinuation<Void, Never>?
        var holdStart: String?
        lazy var lifecycle = AccountLifecycle(store: memory.store, hooks: .init(
            identify: { [unowned self] text in
                let id = String(text.prefix(while: { $0 != "|" }))
                guard AccountStore.validID(id) else { throw AccountLifecycle.Failure.identity }
                if self.failReadAfterIdentify { self.memory.failRead = true }
                return id
            },
            start: { [unowned self] entry in
                self.log.append("start:" + entry.id)
                if self.holdStart == entry.id { await withCheckedContinuation { self.startWait = $0 } }
                if self.failedStarts[entry.id, default: 0] > 0 {
                    self.failedStarts[entry.id, default: 0] -= 1
                    throw TestError.injected
                }
                self.next += 1
                self.live.insert(self.next)
                self.highWater = max(self.highWater, self.live.count)
                self.secretFor[entry.id] = try self.memory.store.key(entry.id) { String(repeating: entry.id == "11" ? "a" : "b", count: 64) }
                if self.failSelection { self.memory.failWrite = true }
                return self.next
            },
            stop: { [unowned self] session, signOut in
                self.log.append("stop:\(session):\(signOut)")
                if self.holdStop { await withCheckedContinuation { self.stopWait = $0 } }
                if self.failedStops.contains(session) { throw TestError.injected }
                self.live.remove(session)
            },
            prepare: { [unowned self] id in
                if self.badFolder == id { throw TestError.injected }
                self.log.append("prepare:" + id)
            },
            authorize: { [unowned self] in !self.denied },
            accessible: { [unowned self] in !self.inaccessible },
            pending: { [unowned self] in self.pending },
            invalidate: { [unowned self] in self.epoch += 1; self.log.append("invalidate") },
            close: { [unowned self] in self.opened = nil; self.log.append("close") },
            open: { [unowned self] entry in self.opened = entry.id; self.log.append("open:" + entry.id) },
            changed: { }
        ))

        func seed() throws {
            _ = try memory.store.add("11", cookies: "11|synthetic-a", key: String(repeating: "a", count: 64))
            _ = try memory.store.add("22", cookies: "22|synthetic-b", key: String(repeating: "b", count: 64))
            try memory.store.select("11")
            try lifecycle.restore()
        }

        func connect() async throws { try await lifecycle.connect() }
    }

    @MainActor static func storage() async throws {
        let memory = Memory(), a = String(repeating: "a", count: 64), b = String(repeating: "b", count: 64)
        try check(try memory.store.all.isEmpty, "fresh install")
        try memory.store.migrate("11", cookies: "11|legacy-synthetic", key: a)
        try check(try memory.store.selected?.id == "11", "migration selects original account")
        try check(try memory.store.entry("11").chatKey == a, "migration preserves exact original encryption key")
        try memory.store.migrate("11", cookies: "11|stale-legacy", key: b)
        try check(try memory.store.entry("11").cookies == "11|legacy-synthetic", "migration is idempotent")
        _ = try memory.store.add("11", cookies: "11|new-synthetic", key: b)
        try check(try memory.store.all.count == 1 && memory.store.entry("11").chatKey == a, "reauth never replaces key or duplicates an account")
        _ = try memory.store.add("22", cookies: "22|synthetic", key: b)
        try memory.store.name("22", "  Synthetic\nRobin\tTwo  ")
        try check(try memory.store.entry("22").name == "Synthetic Robin Two", "names stay on one line")
        try check(try memory.store.selected?.id == "11", "adding does not alter selection before connection succeeds")
        try memory.store.select("22")
        try check(try memory.store.selected?.chatKey == b && memory.store.entry("11").chatKey == a, "selection keeps keys isolated")
        let prior = memory.data
        memory.failWrite = true
        try await refuses("failed selection") { try memory.store.select("11") }
        try check(memory.data == prior, "selection save failure retains complete prior snapshot")
        try await refuses("failed removal") { try memory.store.remove("22") }
        try check(try memory.store.selected?.id == "22" && memory.store.all.count == 2, "removal failure keeps account and key")
        memory.failWrite = false
        try memory.store.remove("11")
        try check(try memory.store.selected?.id == "22", "removing inactive account preserves selected account")
        try memory.store.remove("22")
        try check(try memory.store.all.isEmpty && memory.store.selected == nil, "last removal persists empty catalog without legacy fallback")
        for id in ["", "0", "../11", "11/22", "１２", " 11", "11\n"] {
            try await refuses("unsafe account ID") { _ = try memory.store.add(id, cookies: "synthetic") }
        }
        _ = try memory.store.add("33", cookies: "33|synthetic")
        memory.failWrite = true
        try await refuses("failed generated key save") { _ = try memory.store.key("33") { a } }
        try check(try memory.store.entry("33").chatKey == nil, "failed key save cannot start with an unpersisted key")
        memory.failWrite = false
        _ = try memory.store.key("33") { a }
        try check(try memory.store.key("33") { throw TestError.injected } == a, "persisted key reused without generation")
        memory.data = Data("{broken".utf8)
        let damaged = memory.data
        try await refuses("corrupt storage") { _ = try memory.store.add("44", cookies: "44|synthetic") }
        try check(memory.data == damaged, "unreadable catalog is never overwritten")
        memory.failRead = true
        try await refuses("Keychain locked") { _ = try memory.store.selected }
    }

    @MainActor static func transitions() async throws {
        let f = Fixture()
        try f.seed()
        try await f.connect()
        try check(f.lifecycle.session == 1 && f.opened == "11", "legacy-compatible restore connects selected account")
        let at = f.log.count
        try await f.lifecycle.select("22")
        try check(Array(f.log[at...]).filter { $0.hasPrefix("stop:") || $0.hasPrefix("start:") } == ["stop:1:false", "start:22"], "stop completes before next start, without signing out encrypted device")
        try check(try f.lifecycle.active == "22" && f.memory.store.selected?.id == "22", "selection commits with active connection")
        try await f.lifecycle.select("11")
        try check(f.highWater == 1 && f.epoch == 2 && f.opened == "11", "round-trip switches isolate generations with one connection")
        try check(f.secretFor["11"] != f.secretFor["22"], "each transport receives its own key")
        let stops = f.log.filter { $0.hasPrefix("stop:") }.count
        try await f.lifecycle.remove("22")
        try check(f.lifecycle.active == "11" && f.log.filter { $0.hasPrefix("stop:") }.count == stops, "inactive removal never disconnects current account")
        try await f.lifecycle.remove("11")
        try check(try f.lifecycle.active == nil && f.lifecycle.session == nil && f.memory.store.all.isEmpty && f.live.isEmpty, "active removal closes current session and leaves welcome")
        try check(f.log.contains("stop:3:true"), "active removal uses Rust sign_out")
    }

    @MainActor static func failureRecovery() async throws {
        let f = Fixture()
        try f.seed(); try await f.connect()
        f.denied = true
        try await refuses("app lock denied") { try await f.lifecycle.select("22") }
        try check(f.epoch == 0 && f.lifecycle.session == 1 && !f.lifecycle.busy, "denied unlock leaves account untouched")
        f.denied = false; f.pending = true
        try await refuses("pending send") { try await f.lifecycle.select("22") }
        try await refuses("pending removal") { try await f.lifecycle.remove("11") }
        try check(f.epoch == 0 && f.lifecycle.session == 1, "pending operations block switching and removing")
        f.pending = false; f.badFolder = "22"
        try await refuses("folder inaccessible") { try await f.lifecycle.select("22") }
        try check(f.epoch == 0 && f.lifecycle.session == 1, "preflight file failure retains old connection")
        f.badFolder = nil
        f.failReadAfterIdentify = true
        try await refuses("Keychain unavailable after validation") { try await f.lifecycle.select("22") }
        f.failReadAfterIdentify = false; f.memory.failRead = false
        try check(f.lifecycle.session == 1 && f.epoch == 0, "preflight storage failure leaves prior connection available")
        try await refuses("wrong reauth account") { try await f.lifecycle.signIn("22|synthetic", expected: "11") }
        try check(try f.memory.store.entry("11").cookies == "11|synthetic-a", "mismatched reauthentication never overwrites saved login")
        f.memory.failWrite = true
        try await refuses("login storage refused") { try await f.lifecycle.signIn("33|synthetic") }
        f.memory.failWrite = false
        try check(f.lifecycle.session == 1 && f.epoch == 0, "failed login save leaves current connection intact")
        f.failedStops.insert(1)
        try await refuses("old stop failed") { try await f.lifecycle.select("22") }
        try check(f.lifecycle.session == 1 && f.live == [1] && !f.log.contains("start:22"), "stop failure never starts another account")
        f.failedStops = []; f.failedStarts["22"] = 1
        try await refuses("new start failed") { try await f.lifecycle.select("22") }
        try check(try f.lifecycle.active == "11" && f.opened == "11" && f.memory.store.selected?.id == "11" && f.live.count == 1, "failed switch reconnects prior account and retains selection")
        f.memory.failWrite = true
        try await refuses("active remove save failed") { try await f.lifecycle.remove("11") }
        f.memory.failWrite = false
        try check(try f.lifecycle.active == "11" && f.memory.store.entry("11").chatKey != nil && f.live.count == 1, "failed removal retains key and recovers prior account")
        f.failSelection = true
        try await refuses("selection save failed after start") { try await f.lifecycle.select("22") }
        f.failSelection = false; f.memory.failWrite = false
        try check(try f.lifecycle.active == "11" && f.memory.store.selected?.id == "11" && f.highWater == 1 && f.live.count == 1, "selection save failure stops candidate before rollback")
    }

    @MainActor static func concurrency() async throws {
        let f = Fixture()
        try f.seed(); try await f.connect()
        f.holdStop = true
        let changing = Task { try await f.lifecycle.select("22") }
        for _ in 0..<1000 where f.stopWait == nil { await Task.yield() }
        try check(f.stopWait != nil && f.lifecycle.busy, "switch waits on transport stop")
        try await refuses("concurrent switch") { try await f.lifecycle.select("11") }
        try await f.lifecycle.connect()
        try check(f.live == [1] && !f.log.contains("start:22"), "reconnect cannot race ahead of pending stop")
        f.holdStop = false; f.stopWait?.resume(); f.stopWait = nil
        try await changing.value
        try check(f.lifecycle.active == "22" && f.highWater == 1, "serialized switch completes once")
        f.holdStart = "11"
        let cancelled = Task { try await f.lifecycle.select("11") }
        for _ in 0..<1000 where f.startWait == nil { await Task.yield() }
        try check(f.startWait != nil, "candidate start pending")
        cancelled.cancel(); f.holdStart = nil; f.startWait?.resume(); f.startWait = nil
        try await refuses("cancelled switch") { try await cancelled.value }
        try check(try f.lifecycle.active == "22" && f.memory.store.selected?.id == "22" && f.highWater == 1, "cancelled switch cleans candidate and restores original account")
        let n = Fixture()
        try n.seed()
        n.holdStart = "11"
        let connecting = Task { try await n.lifecycle.connect() }
        for _ in 0..<1000 where n.startWait == nil { await Task.yield() }
        try await refuses("switch during reconnect") { try await n.lifecycle.select("22") }
        try await n.lifecycle.connect()
        n.holdStart = nil; n.startWait?.resume(); n.startWait = nil
        try await connecting.value
        try check(n.log.filter { $0 == "start:11" }.count == 1 && n.highWater == 1, "simultaneous network callbacks start only once")
    }

    @MainActor static func interruptedCleanup() async throws {
        let f = Fixture()
        try f.seed(); try await f.connect()
        f.failSelection = true
        f.failedStops.insert(2)
        try await refuses("candidate cleanup failed") { try await f.lifecycle.select("22") }
        try check(f.lifecycle.active == "11" && f.lifecycle.session == nil && f.live == [2], "failed candidate cleanup leaves prior account offline")
        try check(f.log.filter { $0 == "start:11" }.count == 1 && f.highWater == 1, "rollback does not start a second session when cleanup is uncertain")
        f.failSelection = false; f.memory.failWrite = false
        try await refuses("reconnect must drain candidate") { try await f.lifecycle.connect() }
        try check(f.live == [2] && f.lifecycle.session == nil, "reconnect refuses while candidate still cannot stop")
        f.failedStops = []
        try await f.lifecycle.connect()
        try check(f.lifecycle.session == 3 && f.live == [3] && f.highWater == 1, "reconnect drains candidate before opening prior account")

        let first = Fixture()
        first.failSelection = true; first.failedStops.insert(1)
        try await refuses("first login cleanup failed") { try await first.lifecycle.signIn("22|synthetic") }
        first.failSelection = false; first.memory.failWrite = false
        try await refuses("removing dangling connected candidate") { try await first.lifecycle.remove("22") }
        try check(try first.live == [1] && first.memory.store.entry("22").chatKey != nil, "failed candidate shutdown prevents credential removal")
        first.failedStops = []
        try await first.lifecycle.remove("22")
        try check(try first.live.isEmpty && first.memory.store.all.isEmpty, "candidate is stopped before removing a saved inactive entry")

        let locked = Fixture()
        try locked.seed(); try await locked.connect()
        locked.holdStart = "22"
        let task = Task { try await locked.lifecycle.select("22") }
        for _ in 0..<1000 where locked.startWait == nil { await Task.yield() }
        try check(locked.startWait != nil, "target start waits before account commit")
        locked.inaccessible = true; locked.holdStart = nil; locked.startWait?.resume(); locked.startWait = nil
        try await refuses("lock during switch") { try await task.value }
        try check(try locked.lifecycle.active == "11" && locked.memory.store.selected?.id == "11" && locked.highWater == 1, "locking during switch restores original account without committing target")

        let offline = Fixture()
        try offline.seed(); try await offline.connect()
        offline.failedStarts = ["22": 1, "11": 1]
        try await refuses("both target and rollback unavailable") { try await offline.lifecycle.select("22") }
        try check(try offline.lifecycle.active == "11" && offline.opened == "11" && offline.lifecycle.session == nil && offline.memory.store.selected?.id == "11", "rollback failure leaves original cached account available offline")
        try await offline.lifecycle.connect()
        try check(offline.lifecycle.session != nil && offline.highWater == 1, "offline original account can reconnect later")
    }

    @MainActor static func main() async throws {
        try await storage()
        try await transitions()
        try await failureRecovery()
        try await concurrency()
        try await interruptedCleanup()
        print("AccountTests: \(checks) checks passed (synthetic data only)")
    }
}
