import AVFoundation
import UIKit
import UniformTypeIdentifiers

/// Music uses the normal media audio session and system volume. Interruptions never resume it.
@MainActor final class SongAudio: NSObject, SongOutput {
    var invalidated: (() -> Void)?
    private var player: AVPlayer?
    private var stream: SongStream?
    private var status: NSKeyValueObservation?
    private var playing: NSKeyValueObservation?
    private var timeObserver: Any?
    private var notifications: [NSObjectProtocol] = []
    private var ended: NSObjectProtocol?
    private var playbackFailure: NSObjectProtocol?
    private var watch: Task<Void, Never>?
    private var changed: ((SongPlaybackEvent) -> Void)?
    private var current: () -> Bool = { false }
    private var ownsSession = false
    private var interrupted = false
    private var servicesAvailable = true
    private var start = 0.0, end = 0.0
    private var seeking = false

    var available: Bool {
        !interrupted && servicesAvailable && UIApplication.shared.applicationState == .active
            && UIApplication.shared.isProtectedDataAvailable
    }

    override init() {
        super.init()
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification,
                     UIApplication.protectedDataWillBecomeUnavailableNotification, AVAudioSession.interruptionNotification,
                     AVAudioSession.routeChangeNotification, AVAudioSession.mediaServicesWereLostNotification,
                     AVAudioSession.mediaServicesWereResetNotification] {
            notifications.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] event in
                MainActor.assumeIsolated { self?.receive(event) }
            })
        }
    }

    deinit {
        for token in notifications { NotificationCenter.default.removeObserver(token) }
        if let ended { NotificationCenter.default.removeObserver(ended) }
        if let playbackFailure { NotificationCenter.default.removeObserver(playbackFailure) }
        watch?.cancel()
        player?.pause()
        if let timeObserver { player?.removeTimeObserver(timeObserver) }
        let session = AVAudioSession.sharedInstance()
        if ownsSession, session.category == .playback, session.mode == .default {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
        }
    }

    func open(_ pieces: SongPieces, source: SongSource, current: @escaping () -> Bool,
              changed: @escaping (SongPlaybackEvent) -> Void) {
        close()
        guard available, current() else { changed(.phase(.paused)); return }
        self.current = current; self.changed = changed
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .default)
            try session.setActive(true)
            ownsSession = true
            guard available, current() else { close(); changed(.phase(.paused)); return }
            let stream = SongStream(pieces: pieces, current: current) { [weak self] in self?.fail() }
            self.stream = stream
            let item = stream.item()
            item.preferredForwardBufferDuration = 5
            let player = AVPlayer(playerItem: item)
            self.player = player
            player.automaticallyWaitsToMinimizeStalling = true
            status = item.observe(\.status, options: [.initial, .new]) { [weak self, weak item] _, _ in
                Task { @MainActor in
                    guard let self, let item, self.player?.currentItem === item else { return }
                    if item.status == .failed { self.fail() }
                    else if item.status == .readyToPlay { self.ready(item, source: source) }
                }
            }
            playing = player.observe(\.timeControlStatus, options: [.new]) { [weak self, weak player] _, _ in
                Task { @MainActor in
                    guard let self, let player, self.player === player, self.current() else { return }
                    if player.timeControlStatus == .playing { self.changed?(.phase(.playing)) }
                    else if player.timeControlStatus == .waitingToPlayAtSpecifiedRate { self.changed?(.phase(.loading)) }
                }
            }
            ended = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { [weak self, weak item] _ in
                MainActor.assumeIsolated {
                    guard let self, let item, self.player?.currentItem === item else { return }
                    self.loop()
                }
            }
            playbackFailure = NotificationCenter.default.addObserver(forName: .AVPlayerItemFailedToPlayToEndTime, object: item, queue: .main) { [weak self, weak item] _ in
                MainActor.assumeIsolated {
                    guard let self, let item, self.player?.currentItem === item else { return }
                    self.fail()
                }
            }
            timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.05, preferredTimescale: 1_000), queue: .main) { [weak self, weak player] time in
                MainActor.assumeIsolated {
                    guard let self, let player, self.player === player, self.current(), time.seconds.isFinite else { return }
                    self.changed?(.position(Int(max(0, min(Double(UInt32.max), time.seconds * 1_000)))))
                }
            }
            watch = Task { [weak self, weak player] in
                while !Task.isCancelled {
                    do { try await Task.sleep(nanoseconds: 100_000_000) } catch { return }
                    guard let self, let player, self.player === player else { return }
                    if !self.available || !self.current() { self.halt(); return }
                    if player.currentItem?.status == .failed { self.fail(); return }
                }
            }
        } catch { fail() }
    }

    private func ready(_ item: AVPlayerItem, source: SongSource) {
        guard current(), available, end == 0 else { return }
        let duration = item.duration.seconds
        guard duration.isFinite, duration > 0, duration <= Double(UInt32.max) / 1_000 else { fail(); return }
        let wanted = Double(source.from) / 1_000
        start = wanted < duration ? wanted : 0 // Android also falls back when the actual recording is shorter.
        end = min(duration, start + Double(SongTimeline.part) / 1_000)
        item.forwardPlaybackEndTime = CMTime(seconds: end, preferredTimescale: 1_000)
        loop()
    }

    private func loop() {
        guard let player, end > start, current(), available else { halt(); return }
        guard !seeking else { return }
        seeking = true
        changed?(.phase(.loading))
        player.seek(to: CMTime(seconds: start, preferredTimescale: 1_000), toleranceBefore: .zero, toleranceAfter: .zero) { [weak self, weak player] finished in
            Task { @MainActor in
                guard let self, let player, self.player === player else { return }
                self.seeking = false
                guard finished, self.current(), self.available else { self.halt(); return }
                player.play()
            }
        }
    }

    private func halt(relinquish: Bool = false) {
        let notify = changed
        if relinquish { ownsSession = false }
        close()
        // Also cancel a first piece that is still loading, before there is a player to pause.
        invalidated?()
        notify?(.phase(.paused))
    }

    private func fail() {
        let notify = changed
        close()
        notify?(.phase(.failed))
    }

    private func receive(_ event: Notification) {
        switch event.name {
        case AVAudioSession.interruptionNotification:
            guard let code = (event.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue,
                  let type = AVAudioSession.InterruptionType(rawValue: code) else { return }
            interrupted = type == .began
            if interrupted { halt(relinquish: true) }
        case AVAudioSession.routeChangeNotification:
            let reason = (event.userInfo?[AVAudioSessionRouteChangeReasonKey] as? NSNumber)?.uintValue
            let session = AVAudioSession.sharedInstance()
            if reason == AVAudioSession.RouteChangeReason.categoryChange.rawValue,
               session.category != .playback || session.mode != .default { halt(relinquish: true) }
            else if reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue
                        || reason == AVAudioSession.RouteChangeReason.noSuitableRouteForCategory.rawValue { halt() }
        case AVAudioSession.mediaServicesWereLostNotification, AVAudioSession.mediaServicesWereResetNotification:
            servicesAvailable = event.name == AVAudioSession.mediaServicesWereResetNotification
            if servicesAvailable { interrupted = false }
            halt(relinquish: true)
        default: halt()
        }
    }

    func close() {
        watch?.cancel(); watch = nil
        status = nil; playing = nil
        if let ended { NotificationCenter.default.removeObserver(ended) }; ended = nil
        if let playbackFailure { NotificationCenter.default.removeObserver(playbackFailure) }; playbackFailure = nil
        player?.pause()
        if let timeObserver { player?.removeTimeObserver(timeObserver) }; timeObserver = nil
        player?.replaceCurrentItem(with: nil); player = nil
        stream?.close(); stream = nil
        changed = nil; current = { false }; start = 0; end = 0; seeking = false
        guard ownsSession else { return }
        ownsSession = false
        let session = AVAudioSession.sharedInstance()
        if session.category == .playback, session.mode == .default {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
        }
    }
}

/// AVFoundation sees a local resource. Every byte comes from the existing Rust catalog/note lookup.
@MainActor private final class SongStream: NSObject, @preconcurrency AVAssetResourceLoaderDelegate {
    private let pieces: SongPieces
    private let current: () -> Bool
    private let failed: () -> Void
    private var closed = false
    private var reads: [ObjectIdentifier: (Task<Void, Never>, AVAssetResourceLoadingRequest)] = [:]

    init(pieces: SongPieces, current: @escaping () -> Bool, failed: @escaping () -> Void) {
        self.pieces = pieces; self.current = current; self.failed = failed
    }

    func item() -> AVPlayerItem {
        let asset = AVURLAsset(url: URL(string: "pigeon-note://local/song.m4a")!)
        asset.resourceLoader.setDelegate(self, queue: .main)
        return AVPlayerItem(asset: asset)
    }

    func close() {
        closed = true
        let pending = Array(reads.values)
        reads.removeAll()
        for (task, request) in pending {
            task.cancel()
            if !request.isCancelled { request.finishLoading(with: CancellationError()) }
        }
        pieces.close()
    }

    func resourceLoader(_ loader: AVAssetResourceLoader, didCancel request: AVAssetResourceLoadingRequest) {
        reads.removeValue(forKey: ObjectIdentifier(request))?.0.cancel()
    }

    func resourceLoader(_ loader: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest) -> Bool {
        guard !closed, current() else { return false }
        if let info = request.contentInformationRequest {
            info.contentType = UTType.mpeg4Audio.identifier
            info.contentLength = Int64(pieces.total)
            info.isByteRangeAccessSupported = true
        }
        guard let wanted = request.dataRequest else { request.finishLoading(); return true }
        let id = ObjectIdentifier(request)
        let task = Task { [weak self] in
            guard let self else { return }
            defer { self.reads[id] = nil }
            do {
                guard wanted.requestedOffset >= 0, wanted.requestedOffset <= Int64(self.pieces.total),
                      wanted.currentOffset >= 0, wanted.currentOffset <= Int64(self.pieces.total), wanted.requestedLength >= 0 else { throw SongPieces.Failure.invalid }
                let start = Int(wanted.requestedOffset), total = self.pieces.total
                let end = wanted.requestsAllDataToEndOfResource ? total : start + min(wanted.requestedLength, total - start)
                var offset = max(start, Int(wanted.currentOffset))
                while offset < end {
                    guard !self.closed, self.current(), !Task.isCancelled, !request.isCancelled else { throw CancellationError() }
                    let bytes = try await self.pieces.read(at: offset, count: end - offset)
                    guard !self.closed, self.current(), !Task.isCancelled, !request.isCancelled, !bytes.isEmpty else { throw CancellationError() }
                    wanted.respond(with: bytes)
                    offset += bytes.count
                }
                if !self.closed && !request.isCancelled { request.finishLoading() }
            } catch {
                self.reads[id] = nil
                if !self.closed && !request.isCancelled { request.finishLoading(with: error) }
                if !self.closed && self.current() && !Task.isCancelled && !request.isCancelled { self.failed() }
            }
        }
        reads[id] = (task, request)
        return true
    }
}
