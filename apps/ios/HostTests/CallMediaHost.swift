import Foundation

// Synthetic publisher delivers in willSet order, like Combine's @Published.
final class AnyCancellable {
    let cancel: () -> Void
    init(_ cancel: @escaping () -> Void) { self.cancel = cancel }
    deinit { cancel() }
}

final class CallMediaSubject<Value> {
    var value: Value
    var listeners: [UUID: (Value) -> Void] = [:]
    init(_ value: Value) { self.value = value }
    func sink(_ receive: @escaping (Value) -> Void) -> AnyCancellable {
        let id = UUID()
        listeners[id] = receive
        receive(value)
        return AnyCancellable { [weak self] in self?.listeners[id] = nil }
    }
    func send(_ value: Value) {
        self.value = value
        for listener in Array(listeners.values) { listener(value) }
    }
}

@propertyWrapper final class Published<Value> {
    private var value: Value
    let projectedValue: CallMediaSubject<Value>
    init(wrappedValue: Value) { value = wrappedValue; projectedValue = CallMediaSubject(wrappedValue) }
    var wrappedValue: Value {
        get { value }
        set { projectedValue.send(newValue); value = newValue }
    }
}

@propertyWrapper struct State<Value> {
    final class Box { var value: Value; init(_ value: Value) { self.value = value } }
    let box: Box
    init(wrappedValue: Value) { box = Box(wrappedValue) }
    var wrappedValue: Value { get { box.value } nonmutating set { box.value = newValue } }
}

@MainActor final class CallSession {
    let id = UUID()
    @Published var phase: CallPhase
    init(_ phase: CallPhase) { self.phase = phase }
}

@MainActor final class Calls {
    @Published var current: CallSession?
    var presented: CallSession?
    var waiting: CallSession?
    var active: Bool { current.map { !$0.phase.ended } ?? false }
}

final class NSKeyValueObservation {}
enum CallMediaObservationOption { case new }

final class AVPlayerItem {
    enum Status { case unknown, readyToPlay, failed }
    var status = Status.readyToPlay
    init(url: URL) {}
    init(asset: AVURLAsset) {}
    func observe(_ path: KeyPath<AVPlayerItem, Status>, options: [CallMediaObservationOption],
                 change: @escaping (AVPlayerItem, Any?) -> Void) -> NSKeyValueObservation { NSKeyValueObservation() }
}

final class AVPlayer {
    var currentItem: AVPlayerItem?
    var isMuted = false
    var allowsExternalPlayback = true
    var playing = false
    var plays = 0
    init(url: URL) { currentItem = AVPlayerItem(url: url) }
    init(playerItem: AVPlayerItem) { currentItem = playerItem }
    func play() {
        guard currentItem != nil else { return }
        plays += 1; playing = true
        try! AVAudioSession.sharedInstance().setActive(true)
    }
    func pause() { playing = false }
    func replaceCurrentItem(with item: AVPlayerItem?) { currentItem = item }
}

final class AVURLAsset {
    final class ResourceLoader { func setDelegate(_ delegate: Remembered, queue: DispatchQueue) {} }
    let resourceLoader = ResourceLoader()
    init(url: URL) {}
}

final class Remembered { let data: Data; init(_ data: Data) { self.data = data } }
final class UIImage {}
enum ScenePhase { case active, background }

struct Message {
    enum Kind { case image, camera, video, gif, oncePhoto, replayPhoto, onceVideo }
    let kind: Kind
    var id = "media", thread = "thread"
}

@MainActor final class Model {
    var storyEnvironment: StoryEnvironment {
        StoryEnvironment(enabled: true, online: true, foreground: !hidden, account: "demo", session: accountGeneration)
    }
    var accountGeneration = 1
    var hidden = false
    var demo = false
    lazy var media = Media()
    var requests: [String] = []
    var beforeAsk: ((String) -> Void)?
    func isCurrentAccount(_ generation: Int) -> Bool { accountGeneration == generation }
    func ask(_ name: String, _ fields: [String: Any], in thread: String = "", slow: Bool = false) async throws -> [String: Any] {
        requests.append(name)
        beforeAsk?(name)
        if name == "chat_with" { return ["thread": "story-thread"] }
        return name == "view_once" ? ["bytes": Data("private synthetic video".utf8).base64EncodedString()] : ["open": true]
    }
}

extension Dictionary where Key == String, Value == Any { func words(_ key: String) -> String? { self[key] as? String } }

@MainActor final class Media {
    var local = URL(fileURLWithPath: "/synthetic/video.mp4")
    var beforeFile: (() -> Void)?
    var beforeStream: (() -> Void)?
    var nextStream: VideoStream?
    func still(_ message: Message, automatic: Bool) async -> UIImage? { UIImage() }
    func file(_ message: Message, quiet: Bool, reload: Bool) async -> URL? { beforeFile?(); return local }
}

@MainActor final class VideoStream {
    var closed = false
    var failure: (() -> Void)?
    static func open(_ message: Message, media: Media) async -> VideoStream? { media.beforeStream?(); return media.nextStream }
    func player(onFailure: @escaping () -> Void) -> AVPlayer {
        failure = onFailure
        return AVPlayer(url: URL(fileURLWithPath: "/synthetic/stream.mp4"))
    }
    func close() { closed = true; failure = nil }
}

enum ZoomDetail { struct Source { let file: URL; let generation: Int } }

@MainActor enum Pictures {
    static func load(_ file: URL, edge: Int) async -> UIImage? { UIImage() }
    static func load(_ data: Data, edge: Int) async -> UIImage? { UIImage() }
    static func moving(_ file: URL, edge: Int) async -> UIImage? { UIImage() }
}

struct StoryCard { enum Kind { case video, image }; let kind: Kind; let id = "story" }
struct StoryCursor { struct Person { let own = false, id = "person" }; let shown: StoryCard; let who = Person() }
struct StoryClock {}
@MainActor final class StoryFiles {
    func discard(_ card: StoryCard) {}
    var beforeMedia: ((Bool) -> Void)?
    func media(_ card: StoryCard, model: Model, still: Bool = false) async -> URL? {
        beforeMedia?(still)
        return URL(fileURLWithPath: still ? "/synthetic/poster.jpg" : "/synthetic/story.mp4")
    }
    func close() {}
}

// The task bodies and methods are extracted from production below these fixtures.
@MainActor struct CallMediaShown {
    let model: Model
    let media: Media
    let message: Message
    let active = true
    let callMedia = CallMedia.shared
    @State var image: UIImage? = nil
    @State var detailFile: ZoomDetail.Source? = nil
    @State var player: AVPlayer? = nil
    @State var failed = false
    @State var stream: VideoStream? = nil
    @State var whole = false
    @State var retryingFile = false
    @State var observation: NSKeyValueObservation? = nil
    @State var loading = false
    @State var playback = CallMediaPlayback()
}

@MainActor struct CallMediaOnce {
    let model: Model
    let message: Message
    let callMedia = CallMedia.shared
    let scene = ScenePhase.active
    let recording = false
    @State var image: UIImage? = nil
    @State var player: AVPlayer? = nil
    @State var playback = CallMediaPlayback()
    @State var loader: Remembered? = nil
    @State var failed = false
    @State var closed = false
    @State var captured = false
    @State var callBlocked = false
    @State var dismissed = false
    func dismiss() { dismissed = true }
}

@MainActor struct CallMediaStoryView {
    @State var retrying = false
    let model: Model
    let playback = StoryPlayback()
    @State var cursor: StoryCursor?
    @State var clock = StoryClock()
    @State var progress = 0.0
    @State var noticed = false
    @State var reply = ""
    @State var thread: String? = nil
    @State var writing = false
    @State var held = false
    @State var lastTick = Date()
    @State var loadedStory: String? = nil
    var paused: Bool { CallMedia.shared.blocked && cursor?.shown.kind == .video }
}
