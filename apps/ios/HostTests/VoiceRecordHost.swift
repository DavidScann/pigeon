import Foundation

// Synthetic platform objects for the production Recorder. Audio bytes are deliberately not microphone data.
// The runner adapts Objective-C annotations and the delivery queue on Linux; recorder bodies run unchanged.
protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> { var wrappedValue: Value }

final class UIApplication {
    enum State { case active, inactive, background }
    static let shared = UIApplication()
    var applicationState = State.active
    var isProtectedDataAvailable = true
    static let willResignActiveNotification = Notification.Name("HostWillResignActive")
    static let didEnterBackgroundNotification = Notification.Name("HostDidEnterBackground")
    static let didBecomeActiveNotification = Notification.Name("HostDidBecomeActive")
    static let protectedDataWillBecomeUnavailableNotification = Notification.Name("HostProtectedDataUnavailable")
}

struct UISelectionFeedbackGenerator { func selectionChanged() {} }
struct UIImpactFeedbackGenerator {
    enum Style { case medium }
    init(style: Style) {}
    func impactOccurred() {}
}

enum Engine { struct Refused: Error { let code: String } }
enum Toast {
    static var messages: [String] = []
    static func say(_ text: String) { messages.append(text) }
}

struct OutFile: Equatable {
    let path: String
    let name: String
    let mime: String
    let shape: [Int]
    let voice: Bool
}

let AVFormatIDKey = "format", AVSampleRateKey = "rate", AVNumberOfChannelsKey = "channels", AVEncoderBitRateKey = "bitrate"
let kAudioFormatMPEG4AAC = 1
let AVAudioSessionInterruptionTypeKey = "interruption", AVAudioSessionRouteChangeReasonKey = "route"

final class AVAudioSession {
    static let interruptionNotification = Notification.Name("HostInterruption")
    static let routeChangeNotification = Notification.Name("HostRouteChange")
    static let mediaServicesWereLostNotification = Notification.Name("HostAudioLost")
    static let mediaServicesWereResetNotification = Notification.Name("HostAudioReset")
    enum Permission { case granted, denied, undetermined }
    enum Category { case playAndRecord, playback }
    enum Mode { case `default`, spokenAudio, voiceChat }
    struct Options: OptionSet {
        let rawValue: Int
        static let defaultToSpeaker = Options(rawValue: 1)
        static let allowBluetoothHFP = Options(rawValue: 2)
        static let notifyOthersOnDeactivation = Options(rawValue: 4)
    }
    enum InterruptionType: UInt { case began = 1, ended = 0 }
    enum RouteChangeReason: UInt { case oldDeviceUnavailable = 2, categoryChange = 3, noSuitableRouteForCategory = 7 }
    private static let shared = AVAudioSession()
    static func sharedInstance() -> AVAudioSession { shared }
    var recordPermission = Permission.granted
    var requests: [(Bool) -> Void] = []
    var active = false
    var category: Category?
    var mode = Mode.default
    var failCategory = false
    var failActivation = false
    var activations = 0
    var deactivations = 0
    func requestRecordPermission(_ answer: @escaping (Bool) -> Void) { requests.append(answer) }
    func setCategory(_ category: Category, mode: Mode, options: Options = []) throws {
        if failCategory { throw Engine.Refused(code: "category") }
        self.category = category
        self.mode = mode
    }
    func setActive(_ value: Bool, options: Options = []) throws {
        if value && failActivation { throw Engine.Refused(code: "activation") }
        active = value
        if value { activations += 1 } else { deactivations += 1 }
    }
    func answer(_ allowed: Bool) {
        recordPermission = allowed ? .granted : .denied
        let answers = requests
        requests = []
        for answer in answers { answer(allowed) }
    }
    func reset() {
        precondition(requests.isEmpty)
        recordPermission = .granted
        (active, failCategory, failActivation) = (false, false, false)
        (activations, deactivations) = (0, 0)
    }
}

protocol AVAudioRecorderDelegate: AnyObject {
    func audioRecorderDidFinishRecording(_ recorder: AVAudioRecorder, successfully flag: Bool)
    func audioRecorderEncodeErrorDidOccur(_ recorder: AVAudioRecorder, error: Error?)
}

final class AVAudioRecorder {
    static var instances: [AVAudioRecorder] = []
    static var failsToRecord = false
    static var failsToInitialize = false
    static var lengths: [URL: Double] = [:]
    let url: URL
    weak var delegate: AVAudioRecorderDelegate?
    var isMeteringEnabled = false
    var isRecording = false
    var currentTime = 0.0
    var requestedDuration = 0.0
    var stops = 0
    var power: Float = -20
    init(url: URL, settings: [String: Int]) throws {
        if Self.failsToInitialize { throw Engine.Refused(code: "recorder") }
        self.url = url
        Self.instances.append(self)
    }
    func record(forDuration duration: Double) -> Bool {
        requestedDuration = duration
        // Also create a partial file on failure to exercise cleanup of a refused start.
        try! Data("synthetic AAC payload".utf8).write(to: url)
        isRecording = !Self.failsToRecord
        return isRecording
    }
    func stop() {
        if isRecording { Self.lengths[url] = currentTime }
        isRecording = false
        stops += 1
    }
    func updateMeters() {}
    func averagePower(forChannel: Int) -> Float { power }
    func complete(at seconds: Double) {
        Self.lengths[url] = seconds
        isRecording = false
        currentTime = 0 // AVAudioRecorder can reset its clock once the hardware stops.
        delegate?.audioRecorderDidFinishRecording(self, successfully: true)
    }
}

protocol AVAudioPlayerDelegate: AnyObject {
    func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool)
    func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?)
}

final class AVAudioPlayer {
    static var instances: [AVAudioPlayer] = []
    static var failsToPlay = false
    static var failsToInitialize = false
    let url: URL
    let duration: Double
    weak var delegate: AVAudioPlayerDelegate?
    var currentTime = 0.0
    var enableRate = false
    var rate: Float = 1
    var isPlaying = false
    var pauses = 0
    var stops = 0
    var plays = 0
    init(contentsOf url: URL) throws {
        if Self.failsToInitialize { throw Engine.Refused(code: "player") }
        guard FileManager.default.fileExists(atPath: url.path), let seconds = AVAudioRecorder.lengths[url] else { throw Engine.Refused(code: "file") }
        self.url = url
        duration = seconds
        Self.instances.append(self)
    }
    func play() -> Bool { plays += 1; isPlaying = !Self.failsToPlay; return isPlaying }
    func pause() { isPlaying = false; pauses += 1 }
    func stop() { isPlaying = false; currentTime = 0; stops += 1 }
    func complete(successfully: Bool = true) { isPlaying = false; delegate?.audioPlayerDidFinishPlaying(self, successfully: successfully) }
    func fail() { isPlaying = false; delegate?.audioPlayerDecodeErrorDidOccur(self, error: Engine.Refused(code: "decode")) }
}
