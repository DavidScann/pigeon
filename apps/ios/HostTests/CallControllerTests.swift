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
    struct Member: Identifiable { let id: String; let shown: String }
    let title: String
    let plainGroup, single, held, blocked, restricted, encrypted, group: Bool
    let members: [Member]
    init(_ row: Row) {
        title = row.text("title"); group = row.flag("group"); plainGroup = group && !row.flag("encrypted")
        single = !group; held = row.flag("held"); blocked = row.flag("blocked"); restricted = row.flag("restricted"); encrypted = row.flag("encrypted")
        members = [Member(id:"1",shown:"You"),Member(id:"2",shown:"Synthetic peer"),Member(id:"3",shown:"Synthetic member")]
    }
}
@MainActor final class Model {
    struct Player { func stop() {} }
    let player = Player()
    func callEnded() { endedCalls += 1 }
    var account: String? = "1", session: Int? = 1
    var inbox = "/synthetic/inbox"
    var hidden = false, expired = false, demo = false
    var group = false, blocked = false
    var endedCalls = 0
    lazy var calls = Calls()
    func ask(_ what: String, in thread: String) async throws -> Row {
        if what == "peer" { return ["peer":"2", "itself":false] }
        return ["title":"Synthetic call", "group":group, "blocked":blocked, "encrypted":false]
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
        case "people": return ["people":[["id":"2","muted":true,"ringing":false]]]
        default: return [:]
        }
    }
    static func tell(_ row: Row) { messages.append(row) }
    static func end(_ handle: UInt64) { if handle != 0 { ended.append(handle) } }
    static func reset() { messages = []; ended = []; hold = false; gate = nil; newsEvent = 0 }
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
            await model.calls.invite(call,people:["1","2","2","3","999"])
            precondition(CallBridge.messages.last { $0.text("op") == "invite" }?["people"] as? [String] == ["2","3"])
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
        print("Call controller: confirmation, account races, consent, ring expiry, group invites and permission denial passed")
    }
}
