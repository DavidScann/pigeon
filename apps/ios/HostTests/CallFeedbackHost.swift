import Foundation

// Synthetic framework surfaces only. There are deliberately no audio-session mutators.
typealias SystemSoundID = UInt32
typealias OSStatus = Int32
typealias CFURL = URL
let noErr: OSStatus = 0
let kSystemSoundID_Vibrate: SystemSoundID = 4095
let kAudioServicesPropertyIsUISound: UInt32 = 1

enum FeedbackHardware {
    nonisolated(unsafe) static var events: [String] = []
    nonisolated(unsafe) static var sounds: [SystemSoundID: URL] = [:]
    nonisolated(unsafe) static var uiSounds = Set<SystemSoundID>()
    nonisolated(unsafe) static var next: SystemSoundID = 5000
    nonisolated(unsafe) static var createFails = false, settingsFail = false, playerThrows = false, playerPlays = true
    nonisolated(unsafe) static var silent = false, haptics = true
    nonisolated(unsafe) static var loopCount = 0
    nonisolated(unsafe) static var volume: Float = 0
    static func reset() {
        precondition(sounds.isEmpty, "sound IDs leaked between cases")
        events = []; uiSounds = []; createFails = false; settingsFail = false
        playerThrows = false; playerPlays = true; silent = false; haptics = true
        loopCount = 0; volume = 0
    }
}

func AudioServicesCreateSystemSoundID(_ url: CFURL, _ sound: UnsafeMutablePointer<SystemSoundID>) -> OSStatus {
    FeedbackHardware.events.append("sound:create")
    guard !FeedbackHardware.createFails, (try? Data(contentsOf: url)) == CallFeedbackTone.incoming else { return -1 }
    FeedbackHardware.next += 1; sound.pointee = FeedbackHardware.next
    FeedbackHardware.sounds[sound.pointee] = url
    return noErr
}
func AudioServicesSetProperty(_ property: UInt32, _ specifierSize: UInt32, _ specifier: UnsafeRawPointer,
                              _ size: UInt32, _ value: UnsafeRawPointer) -> OSStatus {
    precondition(property == kAudioServicesPropertyIsUISound && specifierSize == 4 && size == 4, "public UI-sound property only")
    precondition(value.load(as: UInt32.self) == 1, "must honor ring/silent and volume settings")
    FeedbackHardware.events.append("sound:settings")
    guard !FeedbackHardware.settingsFail else { return -1 }
    FeedbackHardware.uiSounds.insert(specifier.load(as: SystemSoundID.self))
    return noErr
}
func AudioServicesPlaySystemSound(_ sound: SystemSoundID) {
    precondition(FeedbackHardware.sounds[sound] != nil && FeedbackHardware.uiSounds.contains(sound), "only successfully configured app-created sounds can play")
    FeedbackHardware.events.append(FeedbackHardware.silent ? "sound:muted" : "sound:play")
}
func AudioServicesPlayAlertSound(_ sound: SystemSoundID) {
    precondition(sound == kSystemSoundID_Vibrate, "only the public vibration constant")
    FeedbackHardware.events.append(FeedbackHardware.haptics ? "vibrate" : "vibration:disabled")
}
@discardableResult func AudioServicesDisposeSystemSoundID(_ sound: SystemSoundID) -> OSStatus {
    precondition(FeedbackHardware.sounds.removeValue(forKey: sound) != nil, "sound disposed once")
    FeedbackHardware.uiSounds.remove(sound)
    FeedbackHardware.events.append("sound:dispose")
    return noErr
}

final class AVAudioPlayer {
    struct Failure: Error {}
    var numberOfLoops = 0 { didSet { FeedbackHardware.loopCount = numberOfLoops } }
    var volume: Float = 1 { didSet { FeedbackHardware.volume = volume } }
    var playing = false
    init(data: Data) throws {
        precondition(data == CallFeedbackTone.ringback, "incoming audio must never use a media player")
        FeedbackHardware.events.append("ringback:create")
        if FeedbackHardware.playerThrows { throw Failure() }
    }
    func play() -> Bool {
        FeedbackHardware.events.append("ringback:play")
        playing = FeedbackHardware.playerPlays; return playing
    }
    func stop() { FeedbackHardware.events.append("ringback:stop"); playing = false }
    deinit { if playing { FeedbackHardware.events.append("ringback:release") } }
}

// Minimal synchronous Combine-like streams preserve @Published's willSet ordering.
// Notification delivery also stays synchronous in these single-main-actor tests.
protocol ObservableObject: AnyObject {}
@MainActor final class AnyCancellable: Hashable {
    private var action: (@MainActor () -> Void)?
    init(_ action: @escaping @MainActor () -> Void) { self.action = action }
    func cancel() { let action = action; self.action = nil; action?() }
    func store(in set: inout Set<AnyCancellable>) { set.insert(self) }
    nonisolated static func == (a: AnyCancellable, b: AnyCancellable) -> Bool { a === b }
    nonisolated func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }
    deinit { MainActor.assumeIsolated { cancel() } }
}

@MainActor struct FeedbackPublisher<Value> {
    let subscribe: (@escaping @MainActor (Value) -> Void) -> AnyCancellable
    func sink(_ action: @escaping @MainActor (Value) -> Void) -> AnyCancellable { subscribe(action) }
    func receive(on queue: DispatchQueue) -> Self { self }
    func map<Other>(_ change: @escaping @MainActor (Value) -> Other) -> FeedbackPublisher<Other> {
        FeedbackPublisher<Other> { receive in sink { receive(change($0)) } }
    }
    func combineLatest<Other>(_ other: FeedbackPublisher<Other>) -> FeedbackPublisher<(Value, Other)> {
        FeedbackPublisher<(Value, Other)> { receive in
            var a: [Value] = [], b: [Other] = []
            @MainActor func changed() { if let a = a.first, let b = b.first { receive((a, b)) } }
            let first = sink { a = [$0]; changed() }
            let second = other.sink { b = [$0]; changed() }
            return AnyCancellable { first.cancel(); second.cancel() }
        }
    }
    func combineLatest<B, C>(_ b: FeedbackPublisher<B>, _ c: FeedbackPublisher<C>) -> FeedbackPublisher<(Value, B, C)> {
        combineLatest(b).combineLatest(c).map { ($0.0.0, $0.0.1, $0.1) }
    }
    func combineLatest<B, C, D>(_ b: FeedbackPublisher<B>, _ c: FeedbackPublisher<C>, _ d: FeedbackPublisher<D>) -> FeedbackPublisher<(Value, B, C, D)> {
        combineLatest(b, c).combineLatest(d).map { ($0.0.0, $0.0.1, $0.0.2, $0.1) }
    }
}

@MainActor final class FeedbackSubject<Value> {
    var value: Value
    var receivers: [UUID: @MainActor (Value) -> Void] = [:]
    init(_ value: Value) { self.value = value }
    var publisher: FeedbackPublisher<Value> {
        FeedbackPublisher { [self] receive in
            let id = UUID(); receivers[id] = receive; receive(value)
            return AnyCancellable { [weak self] in self?.receivers[id] = nil }
        }
    }
    func send(_ value: Value) {
        for receive in Array(receivers.values) { receive(value) }
        self.value = value
    }
}
@MainActor @propertyWrapper struct Published<Value> {
    let subject: FeedbackSubject<Value>
    init(wrappedValue: Value) { subject = FeedbackSubject(wrappedValue) }
    var wrappedValue: Value { get { subject.value } nonmutating set { subject.send(newValue) } }
    var projectedValue: FeedbackPublisher<Value> { subject.publisher }
}

@MainActor enum FeedbackNotifications {
    static var subjects: [Notification.Name: FeedbackSubject<Notification>] = [:]
    static func publisher(_ name: Notification.Name) -> FeedbackPublisher<Notification> {
        if subjects[name] == nil { subjects[name] = FeedbackSubject(Notification(name: name)) }
        // Real notifications have no initial value.
        let subject = subjects[name]!
        return FeedbackPublisher { receive in
            let id = UUID(); subject.receivers[id] = receive
            return AnyCancellable { subject.receivers[id] = nil }
        }
    }
    static func send(_ name: Notification.Name, info: [AnyHashable: Any] = [:]) {
        subjects[name]?.send(Notification(name: name, userInfo: info))
    }
}
extension NotificationCenter {
    @MainActor func publisher(for name: Notification.Name) -> FeedbackPublisher<Notification> { FeedbackNotifications.publisher(name) }
}

@MainActor final class UIApplication {
    enum State { case active, inactive, background }
    static let shared = UIApplication()
    var applicationState = State.active
    var isProtectedDataAvailable = true
    static let willResignActiveNotification = Notification.Name("willResign")
    static let didEnterBackgroundNotification = Notification.Name("background")
    static let didBecomeActiveNotification = Notification.Name("didBecome")
    static let protectedDataWillBecomeUnavailableNotification = Notification.Name("protectedUnavailable")
    static let protectedDataDidBecomeAvailableNotification = Notification.Name("protectedAvailable")
}
enum AVAudioSession {
    enum InterruptionType: UInt { case began = 1, ended = 0 }
    static let interruptionNotification = Notification.Name("audioInterruption")
    static let mediaServicesWereLostNotification = Notification.Name("mediaLost")
    static let mediaServicesWereResetNotification = Notification.Name("mediaReset")
}
let AVAudioSessionInterruptionTypeKey = "interruptionType"
struct FeedbackRoutes { var isActive = false, isInterrupted = false }
@MainActor final class CallAudio { @Published var routes = FeedbackRoutes() }
@MainActor final class CallSession {
    let id = UUID()
    let origin: CallOrigin
    let incoming: Bool
    let until: Date?
    let audio = CallAudio()
    var accepted: Bool
    @Published var phase: CallPhase
    @Published var answering = false
    init(origin: CallOrigin, incoming: Bool) {
        self.origin = origin; self.incoming = incoming; accepted = !incoming
        until = incoming ? Date().addingTimeInterval(120) : nil
        phase = incoming ? .incoming : .ringing
    }
}
@MainActor final class Calls: ObservableObject {
    @Published var current: CallSession?
    @Published var waiting: CallWaitingOffer?
    @Published var presented: CallSession?
}
@MainActor final class Model: ObservableObject {
    @Published var account: String? = "synthetic"
    @Published var accountBusy = false
    @Published var expired = false
    @Published var hidden = false
    var demo = false
    var session: Int? = 3
    var inbox = "/synthetic/inbox"
    var origin: CallOrigin { CallOrigin(account: account!, inbox: inbox, session: session!) }
}
