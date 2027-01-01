import Foundation

// Platform shims for executing the unchanged SongAudio/SongStream bodies on Linux.
// The existing recorder host supplies UIApplication and the synthetic media audio session.
final class NotificationCenter {
    final class Observer: NSObject {
        let name: Notification.Name?
        weak var object: AnyObject?
        let scoped: Bool
        let block: (Notification) -> Void
        init(_ name: Notification.Name?, _ object: Any?, _ block: @escaping (Notification) -> Void) {
            self.name = name; self.object = object as AnyObject?; scoped = object != nil; self.block = block
        }
    }
    static let `default` = NotificationCenter()
    private var observers: [Observer] = []
    func addObserver(forName name: Notification.Name?, object: Any?, queue: OperationQueue?, using block: @escaping (Notification) -> Void) -> NSObjectProtocol {
        let observer = Observer(name, object, block); observers.append(observer); return observer
    }
    func removeObserver(_ token: Any) { observers.removeAll { $0 === token as AnyObject } }
    func snapshot(_ name: Notification.Name) -> [(Notification) -> Void] { observers.filter { $0.name == name }.map(\.block) }
    func post(name: Notification.Name, object: Any?, userInfo: [AnyHashable: Any]? = nil) {
        let event = Notification(name: name, object: object, userInfo: userInfo)
        for observer in observers where observer.name == name && (!observer.scoped || observer.object === object as AnyObject?) { observer.block(event) }
    }
}

extension Notification.Name {
    static let AVPlayerItemDidPlayToEndTime = Self("HostSongEnd")
    static let AVPlayerItemFailedToPlayToEndTime = Self("HostSongFailedEnd")
}

struct CMTime {
    var seconds: Double
    init(seconds: Double, preferredTimescale: Int32) { self.seconds = seconds }
    static let zero = Self(seconds: 0, preferredTimescale: 1_000)
}
struct NSKeyValueObservingOptions: OptionSet {
    let rawValue: Int
    static let initial = Self(rawValue: 1), new = Self(rawValue: 2)
}
struct NSKeyValueObservedChange<Value> {}
final class NSKeyValueObservation {
    private let remove: () -> Void
    init(_ remove: @escaping () -> Void) { self.remove = remove }
    deinit { remove() }
}

final class AVPlayerItem: NSObject {
    enum Status { case unknown, readyToPlay, failed }
    let asset: AVURLAsset
    var status = Status.unknown { didSet { for notify in observers.values { notify() } } }
    var duration = CMTime(seconds: 90, preferredTimescale: 1_000)
    var forwardPlaybackEndTime = CMTime.zero
    var preferredForwardBufferDuration = 0.0
    private var observers: [UUID: () -> Void] = [:]
    init(asset: AVURLAsset) { self.asset = asset }
    func observe<Value>(_ path: KeyPath<AVPlayerItem, Value>, options: NSKeyValueObservingOptions, changeHandler: @escaping (AVPlayerItem, NSKeyValueObservedChange<Value>) -> Void) -> NSKeyValueObservation {
        let id = UUID()
        observers[id] = { [weak self] in if let self { changeHandler(self, NSKeyValueObservedChange()) } }
        if options.contains(.initial) { observers[id]?() }
        return NSKeyValueObservation { [weak self] in self?.observers[id] = nil }
    }
}

final class AVPlayer: NSObject {
    enum TimeControlStatus { case paused, waitingToPlayAtSpecifiedRate, playing }
    static var instances: [AVPlayer] = []
    var currentItem: AVPlayerItem?
    var automaticallyWaitsToMinimizeStalling = false
    var timeControlStatus = TimeControlStatus.paused { didSet { for notify in observers.values { notify() } } }
    var plays = 0, pauses = 0
    var seeks: [Double] = []
    var pendingSeeks: [(Bool) -> Void] = []
    var holdSeek = false
    private var observers: [UUID: () -> Void] = [:]
    private var ticks: [UUID: (CMTime) -> Void] = [:]
    init(playerItem: AVPlayerItem) { currentItem = playerItem; super.init(); Self.instances.append(self) }
    func play() { plays += 1; timeControlStatus = .playing }
    func pause() { pauses += 1; timeControlStatus = .paused }
    func replaceCurrentItem(with item: AVPlayerItem?) { currentItem = item }
    func seek(to time: CMTime, toleranceBefore: CMTime, toleranceAfter: CMTime, completionHandler: @escaping (Bool) -> Void) {
        seeks.append(time.seconds)
        if holdSeek { pendingSeeks.append(completionHandler) } else { completionHandler(true) }
    }
    func observe<Value>(_ path: KeyPath<AVPlayer, Value>, options: NSKeyValueObservingOptions, changeHandler: @escaping (AVPlayer, NSKeyValueObservedChange<Value>) -> Void) -> NSKeyValueObservation {
        let id = UUID()
        observers[id] = { [weak self] in if let self { changeHandler(self, NSKeyValueObservedChange()) } }
        if options.contains(.initial) { observers[id]?() }
        return NSKeyValueObservation { [weak self] in self?.observers[id] = nil }
    }
    func addPeriodicTimeObserver(forInterval time: CMTime, queue: DispatchQueue?, using callback: @escaping (CMTime) -> Void) -> Any {
        let id = UUID(); ticks[id] = callback; return id
    }
    func removeTimeObserver(_ token: Any) { if let id = token as? UUID { ticks[id] = nil } }
    func tick(_ seconds: Double) { for callback in ticks.values { callback(CMTime(seconds: seconds, preferredTimescale: 1_000)) } }
}

@MainActor protocol AVAssetResourceLoaderDelegate: AnyObject {
    func resourceLoader(_ loader: AVAssetResourceLoader, didCancel request: AVAssetResourceLoadingRequest)
    func resourceLoader(_ loader: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest) -> Bool
}
final class AVURLAsset {
    let url: URL
    let resourceLoader = AVAssetResourceLoader()
    init(url: URL) { self.url = url }
}
final class AVAssetResourceLoader {
    weak var delegate: (any AVAssetResourceLoaderDelegate)?
    func setDelegate(_ delegate: any AVAssetResourceLoaderDelegate, queue: DispatchQueue?) { self.delegate = delegate }
    @MainActor func load(_ request: AVAssetResourceLoadingRequest) -> Bool { delegate?.resourceLoader(self, shouldWaitForLoadingOfRequestedResource: request) == true }
    @MainActor func cancel(_ request: AVAssetResourceLoadingRequest) { request.isCancelled = true; delegate?.resourceLoader(self, didCancel: request) }
}
final class AVAssetResourceLoadingContentInformationRequest {
    var contentType: String?
    var contentLength: Int64 = 0
    var isByteRangeAccessSupported = false
}
final class AVAssetResourceLoadingDataRequest {
    var requestedOffset: Int64
    var currentOffset: Int64
    var requestedLength: Int
    var requestsAllDataToEndOfResource = false
    var responses: [Data] = []
    init(offset: Int64, count: Int) { requestedOffset = offset; currentOffset = offset; requestedLength = count }
    func respond(with bytes: Data) { responses.append(bytes); currentOffset += Int64(bytes.count) }
}
final class AVAssetResourceLoadingRequest {
    var isCancelled = false
    var contentInformationRequest: AVAssetResourceLoadingContentInformationRequest? = AVAssetResourceLoadingContentInformationRequest()
    var dataRequest: AVAssetResourceLoadingDataRequest?
    var finishes = 0
    var error: Error?
    init(offset: Int64? = nil, count: Int = 0) { dataRequest = offset.map { AVAssetResourceLoadingDataRequest(offset: $0, count: count) } }
    func finishLoading() { finishes += 1 }
    func finishLoading(with error: Error) { finishes += 1; self.error = error }
}
enum UTType {
    struct Kind { let identifier: String }
    static let mpeg4Audio = Kind(identifier: "public.mpeg-4-audio")
}
