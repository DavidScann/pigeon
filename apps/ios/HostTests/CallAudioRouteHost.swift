import Foundation

// The production CallAudio controller, port adapter and proximity lease are
// compiled unchanged against this synthetic public API surface. No audio I/O.
protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> { var wrappedValue: Value }

enum CallAudioHost {
    static var events: [String] = []
    static func record(_ event: String) { events.append(event) }
}

final class AVAudioSessionPortDescription {
    let uid: String
    let portName: String
    let portType: AVAudioSession.Port
    init(_ uid: String, _ name: String, _ type: AVAudioSession.Port) {
        self.uid = uid; portName = name; portType = type
    }
}

final class AVAudioSession: NSObject {
    struct Category: RawRepresentable, Equatable {
        let rawValue: String
        static let playAndRecord = Self(rawValue: "playAndRecord")
        static let playback = Self(rawValue: "playback")
    }
    struct Mode: RawRepresentable, Equatable {
        let rawValue: String
        static let voiceChat = Self(rawValue: "voiceChat")
        static let `default` = Self(rawValue: "default")
    }
    struct Port: RawRepresentable, Equatable {
        let rawValue: String
        static let builtInMic = Self(rawValue: "builtInMic")
        static let builtInReceiver = Self(rawValue: "builtInReceiver")
        static let builtInSpeaker = Self(rawValue: "builtInSpeaker")
        static let headphones = Self(rawValue: "headphones")
        static let headsetMic = Self(rawValue: "headsetMic")
        static let bluetoothHFP = Self(rawValue: "bluetoothHFP")
        static let bluetoothLE = Self(rawValue: "bluetoothLE")
        static let bluetoothA2DP = Self(rawValue: "bluetoothA2DP")
        static let carAudio = Self(rawValue: "carAudio")
        static let usbAudio = Self(rawValue: "usbAudio")
    }
    struct CategoryOptions: OptionSet {
        let rawValue: Int
        static let allowBluetoothHFP = Self(rawValue: 1)
    }
    struct SetActiveOptions: OptionSet {
        let rawValue: Int
        static let notifyOthersOnDeactivation = Self(rawValue: 1)
    }
    struct InterruptionOptions: OptionSet {
        let rawValue: UInt
        static let shouldResume = Self(rawValue: 1)
    }
    enum InterruptionType: UInt { case began = 1, ended = 0 }
    enum PortOverride { case none, speaker }
    enum RecordPermission { case granted, denied, undetermined }
    enum RouteChangeReason: UInt { case unknown = 0, newDeviceAvailable = 1, oldDeviceUnavailable = 2, categoryChange = 3, override = 4 }
    struct Route { var inputs: [AVAudioSessionPortDescription]; var outputs: [AVAudioSessionPortDescription] }
    struct SyntheticFailure: Error {}

    static let shared = AVAudioSession()
    static func sharedInstance() -> AVAudioSession { shared }
    static let routeChangeNotification = Notification.Name("RouteChanged")
    static let interruptionNotification = Notification.Name("Interrupted")
    static let mediaServicesWereLostNotification = Notification.Name("ServicesLost")
    static let mediaServicesWereResetNotification = Notification.Name("ServicesReset")
    static let mic = AVAudioSessionPortDescription("mic", "iPhone Microphone", .builtInMic)
    static let ear = AVAudioSessionPortDescription("ear", "Receiver", .builtInReceiver)
    static let loud = AVAudioSessionPortDescription("loud", "Speaker", .builtInSpeaker)
    static let buds = AVAudioSessionPortDescription("buds", "Alice’s AirPods", .bluetoothHFP)
    static let buds2 = AVAudioSessionPortDescription("buds2", "Work headset", .bluetoothHFP)
    static let wire = AVAudioSessionPortDescription("wire", "Wired headset", .headsetMic)

    var category = Category.playback
    var mode = Mode.default
    var categoryOptions: CategoryOptions = []
    var preferredSampleRate = 44_100.0
    var preferredIOBufferDuration = 0.02
    var ioBufferDuration = 0.01
    var sampleRate = 48_000.0
    var recordPermission = RecordPermission.granted
    var availableInputs: [AVAudioSessionPortDescription]? = [mic]
    var currentRoute = Route(inputs: [mic], outputs: [ear])
    var preferredInput: AVAudioSessionPortDescription?
    var defaultRoute = Route(inputs: [mic], outputs: [ear])
    var isActive = false
    var overrideSpeaker = false
    var failNext: String?
    var acceptsInput = true
    var permissionReply: ((Bool) -> Void)?

    func requestRecordPermission(_ completion: @escaping (Bool) -> Void) { permissionReply = completion }
    private func check(_ action: String) throws {
        CallAudioHost.record(action)
        if failNext == action { failNext = nil; throw SyntheticFailure() }
    }
    func setCategory(_ value: Category, mode: Mode, options: CategoryOptions) throws {
        try check("category:" + value.rawValue)
        category = value; self.mode = mode; categoryOptions = options
    }
    func setPreferredSampleRate(_ value: Double) throws { try check("rate"); preferredSampleRate = value }
    func setPreferredIOBufferDuration(_ value: TimeInterval) throws { try check("duration"); preferredIOBufferDuration = value }
    func setActive(_ value: Bool, options: SetActiveOptions = []) throws {
        try check(value ? "active" : "inactive")
        isActive = value
    }
    func setPreferredInput(_ value: AVAudioSessionPortDescription?) throws {
        try check("input:" + (value?.uid ?? "nil"))
        preferredInput = value
        if acceptsInput { settle() }
    }
    func overrideOutputAudioPort(_ value: PortOverride) throws {
        try check(value == .speaker ? "override:speaker" : "override:none")
        overrideSpeaker = value == .speaker
        settle()
    }
    func settle() {
        if overrideSpeaker { currentRoute = Route(inputs: [Self.mic], outputs: [Self.loud]); return }
        if let preferredInput {
            if preferredInput.portType == .builtInMic {
                if defaultRoute.outputs.contains(where: { $0.portType == .headphones || $0.portType == .headsetMic }) {
                    currentRoute = Route(inputs: [preferredInput], outputs: defaultRoute.outputs)
                } else { currentRoute = Route(inputs: [preferredInput], outputs: [Self.ear]) }
            } else { currentRoute = Route(inputs: [preferredInput], outputs: [preferredInput]) }
        } else { currentRoute = defaultRoute }
    }
    func post(_ name: Notification.Name, info: [String: Any] = [:]) {
        NotificationCenter.default.post(name: name, object: self, userInfo: info)
    }
    func changed(_ reason: RouteChangeReason) {
        post(Self.routeChangeNotification, info: [AVAudioSessionRouteChangeReasonKey: NSNumber(value: reason.rawValue)])
    }
    func interrupt(_ began: Bool, resume: Bool = true) {
        post(Self.interruptionNotification, info: [AVAudioSessionInterruptionTypeKey: NSNumber(value: began ? 1 : 0),
             AVAudioSessionInterruptionOptionKey: NSNumber(value: resume ? 1 : 0)])
    }
    func reset() {
        category = .playback; mode = .default; categoryOptions = []
        preferredSampleRate = 44_100; preferredIOBufferDuration = 0.02
        sampleRate = 48_000; recordPermission = .granted
        availableInputs = [Self.mic]; currentRoute = Route(inputs: [Self.mic], outputs: [Self.ear])
        defaultRoute = currentRoute; preferredInput = nil; isActive = false
        overrideSpeaker = false; failNext = nil; acceptsInput = true; permissionReply = nil
        CallAudioHost.events = []
    }
}

let AVAudioSessionInterruptionTypeKey = "interruptionType"
let AVAudioSessionInterruptionOptionKey = "interruptionOptions"
let AVAudioSessionRouteChangeReasonKey = "routeReason"
extension Notification.Name { static let AVAudioEngineConfigurationChange = Notification.Name("EngineChanged") }

@MainActor final class UIDevice {
    enum Idiom { case phone, pad }
    static let current = UIDevice()
    var userInterfaceIdiom = Idiom.phone
    var isProximityMonitoringEnabled = false
}

final class CallAudioGraph {
    static var instances: [CallAudioGraph] = []
    static var failures = 0
    let engine = NSObject()
    let handle: UInt64
    let failed: (Error) -> Void
    var isRunning = true
    init(handle: UInt64, duration: TimeInterval, failed: @escaping (Error) -> Void) throws {
        CallAudioHost.record("graph:start")
        if Self.failures > 0 { Self.failures -= 1; throw AVAudioSession.SyntheticFailure() }
        self.handle = handle; self.failed = failed
        Self.instances.append(self)
    }
    func stop() {
        guard isRunning else { return }
        CallAudioHost.record("graph:stop")
        isRunning = false
    }
}
