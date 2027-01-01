import Foundation

// Only platform/session dependencies are replaced. The actual Calls implementation is compiled.
protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> { var wrappedValue: Value }
typealias Row = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func flag(_ name: String) -> Bool { self[name] as? Bool ?? false }
    func words(_ name: String) -> String? { (self[name] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    func text(_ name: String) -> String { self[name] as? String ?? "" }
    func number(_ name: String) -> Int { self[name] as? Int ?? 0 }
    func rows(_ name: String) -> [Row] { self[name] as? [Row] ?? [] }
}
struct Spot { let id, name: String; var encrypted = false; var group = false }
struct Info {
    struct Member: Identifiable {
        let id, name, nickname: String
        var shown: String { nickname.isEmpty ? name : nickname }
    }
    let title: String
    let plainGroup, single, held, blocked, restricted, encrypted, group: Bool
    let members: [Member]
    init(_ row: Row) {
        title = row.text("title"); group = row.flag("group"); plainGroup = group && !row.flag("encrypted")
        single = !group; held = row.flag("held"); blocked = row.flag("blocked"); restricted = row.flag("restricted"); encrypted = row.flag("encrypted")
        let people = row["members"] as? [Row] ?? [["id":"1","name":"You"], ["id":"2","name":"Synthetic peer"], ["id":"3","name":"Synthetic member"]]
        members = people.map { Member(id: $0.text("id"), name: $0.text("name"), nickname: $0.text("nickname")) }
    }
}
@MainActor final class Model {
    struct Player { func stop() {} }
    let player = Player()
    func callEnded() { endedCalls += 1 }
    var account: String? = "1", session: Int? = 1
    var inbox = "/synthetic/inbox"
    var hidden = false, expired = false, demo = false, accountBusy = false
    var group = false, blocked = false
    var members: [Row]?
    var holdInfo = false
    var infoGate: CheckedContinuation<Row, Never>?
    var questions: [String] = []
    var endedCalls = 0
    let calls: Calls
    init(now: @escaping () -> Date = Date.init) { calls = Calls(now: now) }
    func ask(_ what: String, in thread: String) async throws -> Row {
        questions.append(what)
        if what == "peer" { return ["peer":"2", "itself":false] }
        var row: Row = ["title":"Synthetic call", "group":group, "blocked":blocked, "encrypted":false]
        if let members { row["members"] = members }
        if holdInfo { return await withCheckedContinuation { infoGate = $0 } }
        return row
    }
}
@MainActor enum Vault {
    enum Item { case session, chatKey }
    static func read(_ item: Item) -> String? { item == .session ? "c_user=1; xs=synthetic; datr=synthetic" : String(repeating:"0",count:64) }
}
enum Toast { static func say(_ text: String) {} }
@MainActor final class UIApplication {
    enum State { case active, background }
    static let shared = UIApplication()
    var applicationState = State.active
    var opened = 0
    func open(_ url: URL) async -> Bool { opened += 1; return true }
}
@MainActor final class AVAudioSession {
    static let shared = AVAudioSession()
    static func sharedInstance() -> AVAudioSession { shared }
    var granted = true
    func requestRecordPermission(_ next: @escaping (Bool) -> Void) { next(granted) }
}
@MainActor enum AVCaptureDevice {
    enum MediaType { case video }
    static var granted = true
    static func requestAccess(for kind: MediaType) async -> Bool { granted }
}
@MainActor final class CallAudio {
    static let failedNotification = Notification.Name("PigeonCallAudioFailed")
    var starts: [UInt64] = [], stops = 0
    func start(handle: UInt64) async throws { starts.append(handle) }
    func stop() { stops += 1 }
    func speaker(_ on: Bool) {}
}
@MainActor final class CallVideo {
    var starts: [UInt64] = [], cameraOn = false
    var error: String?
    func start(handle: UInt64, camera: Bool) async throws { starts.append(handle); cameraOn = camera }
    func camera(_ on: Bool) async throws { cameraOn = on }
    func flip() {}
    func stop() { cameraOn = false }
}
struct CallBridgeError: Error { let code: String }
@MainActor enum CallBridge {
    static var messages: [Row] = []
    static var ended: [UInt64] = []
    static var hold = false
    static var gate: CheckedContinuation<Row, Never>?
    static var nextHandle: UInt64 = 1
    static var newsEvent = 0
    static var people: [Row] = []
    static var holdPeople = false, failInvite = false
    static var peopleGate: CheckedContinuation<Row, Never>?
    static func ask(_ row: Row, waiting: Bool = false) async throws -> Row {
        messages.append(row)
        switch row.text("op") {
        case "open", "enter":
            if hold { return await withCheckedContinuation { gate = $0 } }
            defer { nextHandle += 1 }
            return ["handle":NSNumber(value:nextHandle)]
        case "news":
            try await Task.sleep(nanoseconds: 5_000_000)
            let event = newsEvent; newsEvent = 0
            return ["event":event]
        case "people":
            if holdPeople { return await withCheckedContinuation { peopleGate = $0 } }
            return ["people":people]
        case "invite":
            if failInvite { throw CallBridgeError(code: "offline") }
            return [:]
        default: return [:]
        }
    }
    static func tell(_ row: Row) { messages.append(row) }
    static func end(_ handle: UInt64) { if handle != 0 { ended.append(handle) } }
    static func reset() {
        messages = []; ended = []; hold = false; gate = nil; newsEvent = 0
        people = []; holdPeople = false; failInvite = false; peopleGate = nil
    }
}
@MainActor enum Engine {
    static var messages: [Row] = []
    static func ask(_ row: Row) async throws -> Row { messages.append(row); return [:] }
}
struct Question {
    let yes: () async -> Void
    init(title: String, text: String, button: String, yes: @escaping () async -> Void) { self.yes = yes }
    @MainActor static func call(video: Bool, name: String) -> Question {
        Question(title:"External",text:"",button:"") { _ = await UIApplication.shared.open(URL(string:"fb-messenger://threads")!) }
    }
}

@main @MainActor struct CallControllerTests {
    static let spot = Spot(id:"20",name:"Synthetic peer")
    static var ring: Row { ["e2ee":["call_token":"ab", "call_thread":"20", "video_call":true, "call_until_ms":Date().addingTimeInterval(60).timeIntervalSince1970 * 1000]] }
    static func turns(_ count: Int = 15) async { for _ in 0..<count { await Task.yield() }; try? await Task.sleep(nanoseconds:10_000_000) }
    static func eventually(_ condition: () -> Bool) async {
        for _ in 0..<200 {
            if condition() { return }
            try? await Task.sleep(nanoseconds:1_000_000)
        }
        precondition(condition(), "Expected asynchronous work to finish")
    }
    static func main() async throws {
        // Confirmation alone creates no native call. Changing account invalidates its action.
        do {
            CallBridge.reset()
            let model = Model()
            let question = Question.call(model:model,spot:spot,info:Info([:]),video:false,name:"Synthetic peer")
            precondition(CallBridge.messages.isEmpty && !model.calls.active)
            model.account = "9"; model.session = 9
            await question.yes()
            precondition(CallBridge.messages.isEmpty && model.calls.current == nil)
        }
        // A sign-out during native open closes the late handle without starting capture.
        do {
            CallBridge.reset(); CallBridge.hold = true
            let model = Model()
            let task = Task { await model.calls.start(model:model,spot:spot,info:Info([:]),video:false,origin:Calls.origin(model)) }
            await eventually { CallBridge.gate != nil }
            let old = model.calls.current!
            model.calls.stop(); model.account = "9"; model.session = 9
            CallBridge.hold = false; CallBridge.gate?.resume(returning:["handle":NSNumber(value:77)]); CallBridge.gate = nil
            await task.value
            precondition(CallBridge.ended == [77] && old.audio.starts.isEmpty && old.video.starts.isEmpty)
            precondition(model.calls.current == nil)
        }
        // A foreground ring opens a listener but never microphone/camera until explicit answer.
        do {
            CallBridge.reset(); Engine.messages = []
            let model = Model()
            model.calls.receive(status:ring,model:model)
            await turns()
            let call = model.calls.current!
            precondition(call.incoming && call.audio.starts.isEmpty && call.video.starts.isEmpty)
            precondition(CallBridge.messages.first { $0.text("op") == "open" }?["calls"] is NSNull)
            model.hidden = true
            await model.calls.answer(call,camera:true)
            precondition(call.audio.starts.isEmpty && call.video.starts.isEmpty)
            model.hidden = false
            await model.calls.answer(call,camera:false)
            precondition(call.audio.starts.count == 1 && call.video.starts.count == 1 && !call.camera)
            precondition(CallBridge.messages.contains { $0.text("op") == "answer" && $0.flag("consent") })
            await turns()
            precondition(Engine.messages.contains { ($0["session"] as? Int) == 1 })
            let handle = call.audio.starts[0]
            model.calls.stop()
            precondition(CallBridge.ended.contains(handle) && call.phase.ended && !call.canControl)
            model.calls.stop()
            precondition(model.endedCalls == 1)
        }
        // Ring-free status retires an unaccepted offer, and retransmission does not re-open it.
        do {
            CallBridge.reset()
            let model = Model(), status = ring
            model.calls.receive(status:status,model:model); await turns()
            let call = model.calls.current!
            model.calls.receive(status:["e2ee":[:]],model:model)
            precondition(call.phase.ended && call.audio.starts.isEmpty)
            model.calls.dismiss()
            model.calls.receive(status:status,model:model); await turns()
            precondition(model.calls.current == nil)
        }
        // Group audio has no video pump and rings only the explicitly selected members.
        do {
            CallBridge.reset()
            let model = Model(); model.group = true
            await model.calls.start(model:model,spot:spot,info:Info(["group":true]),video:false,origin:Calls.origin(model))
            let call = model.calls.current!
            precondition(call.group && call.audio.starts.count == 1 && call.video.starts.isEmpty)
            precondition(!CallBridge.messages.contains { $0.text("op") == "invite" })
            CallBridge.newsEvent = 5; await eventually { call.phase == .talking }
            precondition(model.calls.prepareInvite(call, people: ["1", "999"]) == nil)
            let confirmation = model.calls.prepareInvite(call, people: ["2","2","3"])!
            precondition(!CallBridge.messages.contains { $0.text("op") == "invite" })
            let sent = await model.calls.invite(call, confirmed: confirmation)
            precondition(sent)
            precondition(CallBridge.messages.last { $0.text("op") == "invite" }?["people"] as? [String] == ["2","3"])
            CallBridge.people = [["id":"2","muted":true,"ringing":false]]
            CallBridge.newsEvent = 9; await turns()
            precondition(call.participants.first?.muted == true && call.participants.first?.name == "Synthetic peer")
            model.calls.stop()
        }
        // Permission denial never opens native signaling. Unsupported group video uses fallback.
        do {
            CallBridge.reset()
            let model = Model(); AVAudioSession.shared.granted = false
            await model.calls.start(model:model,spot:spot,info:Info([:]),video:false,origin:Calls.origin(model))
            precondition(model.calls.current?.phase.ended == true && CallBridge.messages.isEmpty)
            model.calls.stop(); AVAudioSession.shared.granted = true
            let before = UIApplication.shared.opened
            let question = Question.call(model:model,spot:spot,info:Info(["group":true]),video:true,name:"Synthetic group")
            precondition(UIApplication.shared.opened == before)
            await question.yes()
            precondition(UIApplication.shared.opened == before + 1 && CallBridge.messages.isEmpty)
        }
        // A late audio failure can stop only the session whose handle was named.
        do {
            CallBridge.reset()
            let model = Model()
            await model.calls.start(model:model,spot:spot,info:Info([:]),video:false,origin:Calls.origin(model))
            let call = model.calls.current!, handle = model.calls.current!.audio.starts[0]
            NotificationCenter.default.post(name:CallAudio.failedNotification,object:nil,userInfo:["handle":NSNumber(value:handle + 1)])
            await turns()
            precondition(call.canControl)
            NotificationCenter.default.post(name:CallAudio.failedNotification,object:nil,userInfo:["handle":NSNumber(value:handle)])
            await eventually { call.phase.ended }
            precondition(CallBridge.ended.contains(handle))
            model.calls.stop()
        }
        // Handing an unsupported group video ring to Messenger must not decline it first.
        do {
            CallBridge.reset(); Engine.messages = []
            let model = Model(); model.group = true
            model.calls.receive(status:ring,model:model)
            await eventually { model.calls.current != nil }
            precondition(CallBridge.messages.isEmpty)
            await model.calls.external(); await turns()
            precondition(Engine.messages.isEmpty && CallBridge.ended.isEmpty)
            model.calls.stop()
        }
        // An offer that ends during the asynchronous chat lookup never opens a listener.
        do {
            CallBridge.reset()
            let model = Model()
            model.calls.receive(status:ring,model:model)
            model.calls.receive(status:["e2ee":[:]],model:model)
            await turns()
            precondition(model.calls.current == nil && CallBridge.messages.isEmpty)
        }
        await presentationLifetime()
        await quietWaiting()
        await invitationRaces()
        print("Call controller: presentation lifetime, reconnect, waiting expiry/replay, 50-person consent, stale confirmations, account/lock races and permission denial passed")
    }

    static func connected(_ model: Model, video: Bool = false) async -> CallSession {
        await model.calls.start(model: model, spot: spot, info: Info(["group": model.group]), video: video, origin: Calls.origin(model))
        let call = model.calls.current!
        CallBridge.newsEvent = 5
        await eventually { call.phase == .talking }
        return call
    }

    static func offer(_ token: String, until: Date, thread: String = "30") -> Row {
        ["e2ee": ["call_token": token, "call_thread": thread, "video_call": true, "call_until_ms": until.timeIntervalSince1970 * 1000]]
    }

    static func quietWaiting() async {
        final class Clock { var date = Date(timeIntervalSince1970: 2_000) }
        CallBridge.reset(); Engine.messages = []
        let clock = Clock(), model = Model(now: { clock.date })
        let call = await connected(model), handle = call.audio.starts[0]
        model.calls.minimize(call)
        let expires = clock.date.addingTimeInterval(30), questions = model.questions.count
        let second = offer("bc", until: expires)
        model.calls.receive(status: second, model: model)
        precondition(model.calls.waiting?.ring.token == "bc" && model.calls.current === call && model.calls.presented == nil)
        model.calls.receive(status: offer("bc", until: expires.addingTimeInterval(60)), model: model)
        precondition(model.calls.waiting?.ring.until == expires)
        await turns()
        precondition(call.audio.starts == [handle] && call.audio.stops == 0 && CallBridge.ended.isEmpty && Engine.messages.isEmpty)
        precondition(model.questions.count == questions && CallBridge.messages.filter { ["open", "enter", "answer"].contains($0.text("op")) }.count == 1)
        model.calls.receive(status: ["e2ee": [:]], model: model)
        precondition(model.calls.waiting == nil && call.canControl)
        model.calls.receive(status: second, model: model)
        precondition(model.calls.waiting == nil)
        model.calls.receive(status: offer("cd", until: expires), model: model)
        precondition(model.calls.waiting?.ring.token == "cd")
        model.calls.receive(status: second, model: model)
        precondition(model.calls.waiting?.ring.token == "cd")
        clock.date = expires
        model.calls.expireOffers()
        precondition(model.calls.waiting == nil && call.canControl && CallBridge.ended.isEmpty)
        model.calls.receive(status: offer("cd", until: expires.addingTimeInterval(60)), model: model)
        precondition(model.calls.waiting == nil)
        model.calls.receive(status: offer("de", until: expires.addingTimeInterval(60)), model: model)
        precondition(model.calls.waiting?.ring.token == "de")
        model.calls.end(call); model.calls.dismiss()
        model.calls.receive(status: offer("de", until: expires.addingTimeInterval(60)), model: model)
        await turns()
        precondition(model.calls.current == nil && model.calls.waiting == nil && Engine.messages.isEmpty)
        model.calls.stop()

        // The accepted incoming call's own repeated offer is never call waiting.
        CallBridge.reset(); Engine.messages = []
        let incoming = Model(), original = ring
        incoming.calls.receive(status: original, model: incoming)
        await eventually { incoming.calls.current != nil }
        let accepted = incoming.calls.current!
        await incoming.calls.answer(accepted, camera: false)
        incoming.calls.receive(status: original, model: incoming)
        precondition(incoming.calls.waiting == nil)
        incoming.calls.receive(status: offer("ef", until: Date().addingTimeInterval(10)), model: incoming)
        precondition(incoming.calls.waiting != nil)
        incoming.calls.receive(status: original, model: incoming)
        precondition(incoming.calls.waiting?.ring.token == "ef")
        incoming.accountBusy = true
        incoming.calls.receive(status: original, model: incoming)
        precondition(incoming.calls.current == nil && incoming.calls.presented == nil && incoming.calls.waiting == nil)
        incoming.calls.stop()

        // Offer expiry also runs while the native listener is still opening.
        CallBridge.reset(); CallBridge.hold = true
        let stalled = Model()
        stalled.calls.receive(status: offer("fa", until: Date().addingTimeInterval(0.03)), model: stalled)
        await eventually { CallBridge.gate != nil }
        let expired = stalled.calls.current!
        for _ in 0..<60 where !expired.phase.ended { try? await Task.sleep(nanoseconds: 10_000_000) }
        precondition(expired.phase.ended && expired.audio.starts.isEmpty)
        CallBridge.hold = false; CallBridge.gate?.resume(returning: ["handle": NSNumber(value: 402)]); CallBridge.gate = nil
        await turns()
        precondition(CallBridge.ended == [402])
        stalled.calls.stop()

        // Waiting indication expires by itself without another status or a UI action.
        CallBridge.reset()
        let ticking = Model()
        let tickCall = await connected(ticking)
        ticking.calls.receive(status: offer("fb", until: Date().addingTimeInterval(0.03)), model: ticking)
        for _ in 0..<60 where ticking.calls.waiting != nil { try? await Task.sleep(nanoseconds: 10_000_000) }
        precondition(ticking.calls.waiting == nil && tickCall.canControl && CallBridge.ended.isEmpty)
        ticking.calls.stop()
    }

    static func invitationRaces() async {
        CallBridge.reset()
        let model = Model(); model.group = true
        model.members = (2...52).map { ["id": String($0), "name": "Synthetic member \($0)"] }
        let call = await connected(model)
        precondition(model.calls.prepareInvite(call, people: call.candidates.map(\.id)) == nil)
        let fifty = Array(call.candidates.prefix(50).map(\.id))
        let bulk = model.calls.prepareInvite(call, people: fifty)!
        precondition(!CallBridge.messages.contains { $0.text("op") == "invite" })
        model.members?.append(["id": "90", "name": "New member"])
        let sent = await model.calls.invite(call, confirmed: bulk)
        precondition(sent && CallBridge.messages.last { $0.text("op") == "invite" }?["people"] as? [String] == fifty.sorted())
        let replayed = await model.calls.invite(call, confirmed: bulk)
        precondition(!replayed && CallBridge.messages.filter { $0.text("op") == "invite" }.count == 1)
        precondition(call.invited == Set(fifty) && !call.candidates.contains { fifty.contains($0.id) })
        model.calls.stop()

        for changed in ["joined", "removed", "blocked", "hidden", "account"] {
            CallBridge.reset()
            let model = Model(); model.group = true
            let call = await connected(model)
            let request = model.calls.prepareInvite(call, people: ["2", "3"])!
            switch changed {
            case "joined": CallBridge.people = [["id": "2", "ringing": false]]
            case "removed": model.members = [["id": "3", "name": "Still eligible"]]
            case "blocked": model.blocked = true
            case "hidden": model.hidden = true
            default: model.account = "9"; model.session = 9
            }
            let sent = await model.calls.invite(call, confirmed: request)
            precondition(!sent && !CallBridge.messages.contains { $0.text("op") == "invite" })
            model.calls.stop()
        }

        // Locking during fresh lookup prevents a late confirmation from ringing.
        CallBridge.reset()
        let locked = Model(); locked.group = true
        let lockedCall = await connected(locked)
        let lockedRequest = locked.calls.prepareInvite(lockedCall, people: ["3"])!
        locked.holdInfo = true
        let lockTask = Task { await locked.calls.invite(lockedCall, confirmed: lockedRequest) }
        await eventually { locked.infoGate != nil }
        locked.hidden = true
        locked.holdInfo = false; locked.infoGate?.resume(returning: ["group": true]); locked.infoGate = nil
        let afterLock = await lockTask.value
        precondition(!afterLock && !lockedCall.inviting && !CallBridge.messages.contains { $0.text("op") == "invite" })
        locked.calls.stop()

        // Duplicate taps and an ended/replaced call cannot reuse pending confirmation.
        CallBridge.reset()
        let ending = Model(); ending.group = true
        let old = await connected(ending), request = ending.calls.prepareInvite(ending.calls.current!, people: ["3"])!
        CallBridge.holdPeople = true
        let invite = Task { await ending.calls.invite(old, confirmed: request) }
        await eventually { CallBridge.peopleGate != nil }
        let duplicate = await ending.calls.invite(old, confirmed: request)
        precondition(!duplicate)
        ending.calls.end(old)
        CallBridge.holdPeople = false; CallBridge.peopleGate?.resume(returning: ["people": []]); CallBridge.peopleGate = nil
        let afterEnd = await invite.value
        precondition(!afterEnd && !CallBridge.messages.contains { $0.text("op") == "invite" })
        let fresh = await connected(ending)
        let reused = await ending.calls.invite(fresh, confirmed: request)
        precondition(!reused && fresh.canControl)
        ending.calls.stop()

        // Failed sending keeps media connected and requires a new explicit confirmation.
        CallBridge.reset()
        let offline = Model(); offline.group = true
        let offlineCall = await connected(offline), offlineRequest = offline.calls.prepareInvite(offline.calls.current!, people: ["3"])!
        CallBridge.failInvite = true
        let failed = await offline.calls.invite(offlineCall, confirmed: offlineRequest)
        precondition(!failed && offlineCall.canControl && offlineCall.invited.isEmpty && offlineCall.notice != nil)
        CallBridge.failInvite = false
        let automaticRetry = await offline.calls.invite(offlineCall, confirmed: offlineRequest)
        precondition(!automaticRetry && CallBridge.messages.filter { $0.text("op") == "invite" }.count == 1)
        let retry = offline.calls.prepareInvite(offlineCall, people: ["3"])!
        let confirmedRetry = await offline.calls.invite(offlineCall, confirmed: retry)
        precondition(confirmedRetry && offlineCall.audio.starts.count == 1 && CallBridge.ended.isEmpty)
        offline.calls.stop()

        // Opening the picker refreshes candidates read-only, including joined/ringing people.
        CallBridge.reset()
        let refreshing = Model(); refreshing.group = true
        let refreshed = await connected(refreshing)
        refreshing.members = [["id": "1", "name": "You"], ["id": "4", "name": "Available"],
                              ["id": "4", "name": "Duplicate"], ["id": "5", "name": "Ringing"], ["id": "bad", "name": "Invalid"]]
        CallBridge.people = [["id": "5", "ringing": true], ["id": "5", "ringing": true], ["id": "1"], ["id": "bad"]]
        await refreshing.calls.refreshInvitees(refreshed)
        precondition(!refreshed.refreshingInvitees && refreshed.candidates.map(\.id) == ["4"])
        precondition(refreshed.participants.count == 1 && refreshed.participants.first?.ringing == true)
        precondition(!CallBridge.messages.contains { $0.text("op") == "invite" } && refreshed.canControl)
        refreshing.calls.stop()
    }

    static func presentationLifetime() async {
        CallBridge.reset()
        let model = Model()
        let call = await connected(model, video: true)
        let handle = call.audio.starts[0], since = call.connectedAt
        precondition(model.calls.presented === call && call.camera)
        for _ in 0..<3 {
            model.calls.minimize(call)
            precondition(model.calls.current === call && model.calls.presented == nil && model.calls.active)
            precondition(call.audio.starts == [handle] && call.audio.stops == 0 && call.camera)
            model.calls.restore(call)
            precondition(model.calls.presented === call && CallBridge.ended.isEmpty)
        }
        model.calls.dismiss()
        precondition(model.calls.current === call && model.calls.presented == nil && call.canControl)
        await model.calls.start(model: model, spot: spot, info: Info([:]), video: false, origin: Calls.origin(model))
        precondition(model.calls.current === call && CallBridge.messages.filter { $0.text("op") == "open" }.count == 1)
        model.hidden = true
        model.calls.backgrounded(); await turns()
        model.calls.restore(call); model.calls.mute(call); model.calls.speaker(call)
        precondition(model.calls.presented == nil && !call.muted && !call.camera && call.canControl && CallBridge.ended.isEmpty)
        precondition(call.audio.stops == 0)
        model.hidden = false
        CallBridge.newsEvent = 6; await eventually { call.phase == .reconnecting }
        model.calls.restore(call)
        precondition(model.calls.presented === call && call.connectedAt == since)
        CallBridge.newsEvent = 4; await turns()
        precondition(call.phase == .reconnecting)
        CallBridge.newsEvent = 5; await eventually { call.phase == .talking }
        precondition(call.audio.starts == [handle] && call.connectedAt == since)
        let opened = UIApplication.shared.opened
        await model.calls.external()
        precondition(UIApplication.shared.opened == opened && call.canControl && CallBridge.ended.isEmpty)
        model.calls.minimize(call)
        CallBridge.newsEvent = 10; await eventually { call.phase.ended }
        precondition(!model.calls.active && model.calls.presented == nil && CallBridge.ended == [handle])
        model.calls.restore(call); model.calls.end(call)
        precondition(model.calls.presented == nil && CallBridge.ended == [handle] && model.endedCalls == 1)
        let next = await connected(model)
        model.calls.restore(call); model.calls.end(call)
        precondition(model.calls.current === next && model.calls.presented === next && next.canControl)
        model.calls.stop()

        // Closing presentation during native open cannot release or duplicate its reservation.
        CallBridge.reset(); CallBridge.hold = true
        let pending = Model()
        let start = Task { await pending.calls.start(model: pending, spot: spot, info: Info([:]), video: false, origin: Calls.origin(pending)) }
        await eventually { CallBridge.gate != nil }
        let preparing = pending.calls.current!
        pending.calls.dismiss(); pending.calls.minimize(preparing)
        precondition(pending.calls.presented === preparing && !preparing.accepted)
        pending.calls.end(preparing)
        CallBridge.hold = false; CallBridge.gate?.resume(returning: ["handle": NSNumber(value: 401)]); CallBridge.gate = nil
        await start.value
        precondition(CallBridge.ended == [401] && preparing.audio.starts.isEmpty && preparing.phase.ended)
        pending.calls.stop()
    }
}
