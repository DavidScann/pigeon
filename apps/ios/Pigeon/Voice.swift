import AVFoundation
import SwiftUI
import UIKit

/// The same finite, bounded timeline for touch, VoiceOver and the audio hardware.
enum VoiceTimeline {
    static let step = 10.0

    static func time(_ position: Double, duration: Double) -> Double {
        guard duration.isFinite, duration > 0, position.isFinite else { return 0 }
        return min(duration, max(0, position))
    }

    static func seek(_ part: Double, duration: Double) -> Double {
        guard part.isFinite else { return 0 }
        return time(min(1, max(0, part)) * duration, duration: duration)
    }

    static func adjusted(_ part: Double, duration: Double, forward: Bool) -> Double? {
        guard part.isFinite, duration.isFinite, duration > 0 else { return nil }
        return time(seek(part, duration: duration) + (forward ? step : -step), duration: duration) / duration
    }

    static func value(_ part: Double, duration: Double) -> String {
        guard duration.isFinite, duration > 0 else { return "Duration unavailable" }
        return "\(spoken(seek(part, duration: duration))) of \(spoken(duration))"
    }

    private static func spoken(_ time: Double) -> String {
        let seconds = Int(min(86_400_000, max(0, time)).rounded(.down))
        let minutes = seconds / 60, rest = seconds % 60
        let ending = "\(rest) \(rest == 1 ? "second" : "seconds")"
        return minutes == 0 ? ending : "\(minutes) \(minutes == 1 ? "minute" : "minutes"), " + ending
    }
}

/// Plays one voice message at a time, wherever it is shown.
@MainActor final class VoicePlayer: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published private(set) var current: String?
    @Published private(set) var playing = false
    @Published private(set) var at = 0.0
    @Published private(set) var length = 0.0
    @Published private(set) var speed: Float = 1
    private var player: AVAudioPlayer?
    private var file: URL?
    private var clock: Task<Void, Never>?
    private var ownsSession = false
    private var awaitingCompletion = false
    private var interrupted = false
    private var servicesAvailable = true
    private var request: UUID?
    private var observation = UUID()
    private var notifications: [NSObjectProtocol] = []

    private var available: Bool {
        #if os(iOS)
        guard !CallMedia.shared.blocked else { return false }
        #endif
        return !interrupted && servicesAvailable && UIApplication.shared.applicationState == .active
            && UIApplication.shared.isProtectedDataAvailable
    }

    override init() {
        super.init()
        observe()
    }

    deinit {
        for observer in notifications { NotificationCenter.default.removeObserver(observer) }
        clock?.cancel()
        player?.delegate = nil
        player?.stop()
        let session = AVAudioSession.sharedInstance()
        if ownsSession, session.category == .playback, session.mode == .spokenAudio {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
        }
    }

    /// One intent across all bubbles. A late download cannot supersede a newer play, pause or call.
    func requestPlayback() -> UUID? {
        guard available else { return nil }
        let ticket = UUID()
        request = ticket
        return ticket
    }

    func wants(_ ticket: UUID) -> Bool { request == ticket && available }

    func cancel(_ ticket: UUID) { if request == ticket { request = nil } }

    func toggle(_ id: String, _ file: URL) {
        request = nil
        guard available else { return }
        if current == id, self.file == file {
            if playing { pause() } else { resume() }
        } else {
            stop()
            (current, self.file) = (id, file)
            resume()
        }
    }

    private func resume() {
        guard available, let file else { return }
        if awaitingCompletion { pause(rebuild: true) }
        // A notification already queued for the preceding play must not pause this user action.
        observe()
        do {
            let player = try self.player ?? AVAudioPlayer(contentsOf: file)
            guard player.duration.isFinite, player.duration > 0 else { throw Engine.Refused(code: "sound") }
            self.player = player
            length = player.duration
            at = at >= length ? 0 : VoiceTimeline.time(at, duration: length)
            player.currentTime = at
            player.enableRate = true
            player.rate = speed
            player.delegate = self
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .spokenAudio)
            try session.setActive(true)
            ownsSession = true
            guard player.play() else { throw Engine.Refused(code: "sound") }
            playing = true
            watch(player)
        } catch { failed() }
    }

    func seek(_ part: Double) {
        guard current != nil, length > 0, part.isFinite else { return }
        request = nil
        if awaitingCompletion { pause(rebuild: true) }
        at = VoiceTimeline.seek(part, duration: length)
        player?.currentTime = at
    }

    func faster() {
        speed = speed == 1 ? 1.5 : speed == 1.5 ? 2 : 1
        player?.rate = speed
    }

    func stop() {
        request = nil
        clearPlayback()
    }

    /// Natural completion belongs to this clip, not to an intent still downloading another one.
    private func clearPlayback() {
        awaitingCompletion = false
        clock?.cancel()
        clock = nil
        player?.delegate = nil
        player?.stop()
        (player, file, current, playing, at, length) = (nil, nil, nil, false, 0, 0)
        releaseSession()
        observe()
    }

    private func pause(rebuild: Bool = false, relinquish: Bool = false) {
        awaitingCompletion = false
        clock?.cancel()
        clock = nil
        if let player {
            // Audio services may reset the hardware clock before delivering their failure.
            if player.currentTime.isFinite, player.currentTime != 0 || player.isPlaying {
                at = VoiceTimeline.time(player.currentTime, duration: length)
            }
            player.pause()
            if rebuild {
                player.delegate = nil
                player.stop()
                self.player = nil
            }
        }
        playing = false
        if relinquish { ownsSession = false } else { releaseSession() }
    }

    private func releaseSession() {
        guard ownsSession else { return }
        ownsSession = false
        let session = AVAudioSession.sharedInstance()
        // A call or the recorder can have changed categories before its notification is delivered.
        guard session.category == .playback, session.mode == .spokenAudio else { return }
        try? session.setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func failed() {
        pause(rebuild: true)
        Toast.say("This iPhone can’t play this voice message. Try again.")
    }

    private func watch(_ observed: AVAudioPlayer) {
        clock?.cancel()
        clock = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 50_000_000) } catch { return }
                guard !Task.isCancelled, let self, self.player === observed, self.playing else { return }
                if !observed.isPlaying {
                    // The delegate can be queued just behind this tick. Publish the pause now,
                    // retaining its identity so a genuine completion can still reset the timeline.
                    self.pause()
                    self.awaitingCompletion = true
                    return
                }
                self.at = VoiceTimeline.time(observed.currentTime, duration: self.length)
            }
        }
    }

    private func observe() {
        for observer in notifications { NotificationCenter.default.removeObserver(observer) }
        notifications = []
        let stamp = UUID()
        observation = stamp
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification,
                     UIApplication.protectedDataWillBecomeUnavailableNotification,
                     Notification.Name("PigeonCallMediaBlocked"),
                     AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification,
                     AVAudioSession.mediaServicesWereLostNotification, AVAudioSession.mediaServicesWereResetNotification] {
            notifications.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] event in
                MainActor.assumeIsolated {
                    guard let self, self.observation == stamp else { return }
                    self.receive(event)
                }
            })
        }
    }

    private func receive(_ event: Notification) {
        switch event.name {
        case Notification.Name("PigeonCallMediaBlocked"):
            request = nil
            pause(rebuild: true)
        case AVAudioSession.interruptionNotification:
            guard let raw = (event.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue,
                  let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
            interrupted = type == .began
            if interrupted { request = nil; pause(relinquish: true) }
        case AVAudioSession.routeChangeNotification:
            let reason = (event.userInfo?[AVAudioSessionRouteChangeReasonKey] as? NSNumber)?.uintValue
            let session = AVAudioSession.sharedInstance()
            if reason == AVAudioSession.RouteChangeReason.categoryChange.rawValue,
               session.category != .playback || session.mode != .spokenAudio {
                request = nil
                pause(rebuild: true, relinquish: true)
            } else if reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue
                        || reason == AVAudioSession.RouteChangeReason.noSuitableRouteForCategory.rawValue {
                request = nil
                pause()
            }
        case AVAudioSession.mediaServicesWereLostNotification, AVAudioSession.mediaServicesWereResetNotification:
            request = nil
            servicesAvailable = event.name == AVAudioSession.mediaServicesWereResetNotification
            if servicesAvailable { interrupted = false }
            pause(rebuild: true, relinquish: true)
        default:
            request = nil
            pause()
        }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        Task { @MainActor [weak self] in
            guard let self, self.player === player, self.playing || self.awaitingCompletion, !player.isPlaying else { return }
            if flag { self.clearPlayback() } else { self.failed() }
        }
    }

    nonisolated func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        Task { @MainActor [weak self] in
            guard let self, self.player === player else { return }
            self.failed()
        }
    }
}

/// A bubble owns its pending intent; the shared player decides which bubble still has the latest one.
@MainActor final class VoicePlaybackRequest: ObservableObject {
    @Published private(set) var loading = false
    private var task: Task<Void, Never>?
    private var ticket: UUID?
    private weak var player: VoicePlayer?

    deinit { task?.cancel() }

    func start(_ id: String, player: VoicePlayer, current: @escaping () -> Bool, file: @escaping () async -> URL?) {
        guard !loading, current(), let ticket = player.requestPlayback() else { return }
        self.ticket = ticket
        self.player = player
        loading = true
        task = Task { [weak self, weak player] in
            guard !Task.isCancelled, current(), player?.wants(ticket) == true else {
                self?.finish(ticket)
                return
            }
            let found = await file()
            guard let self, self.ticket == ticket else { return }
            defer { self.finish(ticket) }
            guard !Task.isCancelled, current(), let player, player.wants(ticket) else { return }
            guard let found else { Toast.say("Couldn’t load this voice message. Try again."); return }
            player.toggle(id, found)
        }
    }

    func cancel() {
        task?.cancel()
        if let ticket { player?.cancel(ticket) }
        (task, ticket, player, loading) = (nil, nil, nil, false)
    }

    private func finish(_ ticket: UUID) {
        guard self.ticket == ticket else { return }
        player?.cancel(ticket)
        (task, self.ticket, player, loading) = (nil, nil, nil, false)
    }
}

/// Owns the microphone, the unsent file and its review player. Only finish() hands the file to the outbox.
@MainActor final class Recorder: NSObject, ObservableObject, AVAudioRecorderDelegate, AVAudioPlayerDelegate {
    @Published private(set) var state = VoiceRecordState()
    @Published private(set) var levels: [Int] = []
    @Published private(set) var playing = false
    @Published private(set) var position = 0.0
    @Published private(set) var cancelling = false
    @Published private(set) var lockProgress = 0.0
    private var recorder: AVAudioRecorder?
    private var preview: AVAudioPlayer?
    private var file: URL?
    private var clock: Task<Void, Never>?
    private var permission: Task<Void, Never>?
    private var ownsSession = false
    private var awaitingCompletion = false
    private var notifications: [NSObjectProtocol] = []

    var seconds: Double { state.seconds }
    var recording: Bool { state.recording }
    var showing: Bool { state.showing }
    var holding: Bool { state.holding }
    var reviewing: Bool { state.phase == .review }
    var pending: Bool { state.phase == .permission || state.phase == .ready }
    private var callAllowsAudio: Bool {
        #if os(iOS)
        return !CallMedia.shared.blocked
        #else
        return true
        #endif
    }

    override init() {
        super.init()
        let events = NotificationCenter.default
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification, UIApplication.didBecomeActiveNotification,
                     Notification.Name("PigeonCallMediaBlocked"),
                     AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification,
                     AVAudioSession.mediaServicesWereLostNotification, AVAudioSession.mediaServicesWereResetNotification] {
            // Audio notifications can originate off-main. Deliver synchronously on the main queue before
            // another permission answer, gesture release or foreground activation can change this attempt.
            notifications.append(events.addObserver(forName: name, object: nil, queue: .main) { [weak self] event in
                MainActor.assumeIsolated {
                    switch event.name {
                    case UIApplication.willResignActiveNotification: self?.resigned()
                    case UIApplication.didEnterBackgroundNotification: self?.backgrounded()
                    case UIApplication.didBecomeActiveNotification: self?.activated()
                    case Notification.Name("PigeonCallMediaBlocked"): self?.callBegan()
                    case AVAudioSession.interruptionNotification: self?.interrupted(event)
                    case AVAudioSession.routeChangeNotification: self?.routeChanged(event)
                    default: self?.audioLost()
                    }
                }
            })
        }
    }

    deinit {
        for observer in notifications { NotificationCenter.default.removeObserver(observer) }
        permission?.cancel()
        clock?.cancel()
        recorder?.stop()
        preview?.stop()
        if let file { try? FileManager.default.removeItem(at: file) }
        let session = AVAudioSession.sharedInstance()
        if ownsSession, (session.category == .playback && session.mode == .spokenAudio)
            || (session.category == .playAndRecord && session.mode == .default) {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
        }
    }

    /// Reserves this attempt synchronously, before asking permission. Rapid taps cannot queue several starts.
    func start(at file: URL, mode: VoiceRecordState.Mode = .handsFree) {
        guard callAllowsAudio, UIApplication.shared.applicationState == .active, let ticket = state.begin(mode) else { return }
        self.file = file
        levels = []
        (cancelling, lockProgress, position) = (false, 0, 0)
        let session = AVAudioSession.sharedInstance()
        switch session.recordPermission {
        case .granted:
            state.permitted(true, ticket: ticket, prompted: false)
            startIfReady()
        case .denied:
            state.permitted(false, ticket: ticket, prompted: false)
            deleteFile()
            Toast.say("Turn on the microphone for Pigeon in Settings to record.")
        case .undetermined:
            permission = Task { [weak self] in
                guard !Task.isCancelled else { return }
                let allowed = await withCheckedContinuation { next in
                    AVAudioSession.sharedInstance().requestRecordPermission { next.resume(returning: $0) }
                }
                guard !Task.isCancelled, let self, self.state.ticket == ticket, self.state.phase == .permission else { return }
                self.permission = nil
                guard self.state.permitted(allowed, ticket: ticket, prompted: true) else {
                    self.deleteFile()
                    if !allowed { Toast.say("Turn on the microphone for Pigeon in Settings to record.") }
                    return
                }
                // Dismissing the permission alert may not have made the app active yet.
                self.startIfReady()
            }
        @unknown default:
            discard()
        }
    }

    private func startIfReady() {
        guard callAllowsAudio else { if pending { discard() }; return }
        guard state.phase == .ready, UIApplication.shared.applicationState == .active, let file else { return }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .allowBluetoothHFP])
            try session.setActive(true)
            ownsSession = true
            let recorder = try AVAudioRecorder(url: file, settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000,
                AVNumberOfChannelsKey: 1, AVEncoderBitRateKey: 64_000])
            self.recorder = recorder
            recorder.delegate = self
            recorder.isMeteringEnabled = true
            guard recorder.record(forDuration: VoiceRecordState.maximum) else { throw Engine.Refused(code: "sound") }
            state.started(ticket: state.ticket)
            watch()
        } catch { discard(); Toast.say("Couldn’t start recording.") }
    }

    func slide(cancel: Bool, up: Double) {
        guard holding else { return }
        if cancelling != cancel { UISelectionFeedbackGenerator().selectionChanged() }
        cancelling = cancel
        lockProgress = min(1, max(0, up))
    }

    func lock() {
        guard state.lock() else { return }
        (cancelling, lockProgress) = (false, 0)
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
    }

    func released(cancelled: Bool) -> OutFile? {
        // The hardware can reach its cap just before the timer/delegate gets the final turn.
        if holding, recording, !cancelled,
           ((recorder?.currentTime ?? 0) >= VoiceRecordState.maximum || recorder?.isRecording == false) {
            stop()
            return nil
        }
        switch state.release(cancelled: cancelled) {
        case .none: return nil
        case .discard: discard(); return nil
        case .send:
            // Android's one-second minimum belongs to release-to-send; a tapped/locked stop can review
            // any successfully finalized clip, and still needs an explicit send.
            guard stopRecording(minimum: VoiceRecordState.minimum) else { return nil }
            return finish()
        }
    }

    func stop() { _ = stopRecording() }

    /// Stops first, validates the actual file, then offers it for review. The file stays owned here.
    @discardableResult private func stopRecording(minimum: Double = 0) -> Bool {
        guard recording, let recorder else { return false }
        clock?.cancel()
        clock = nil
        recorder.delegate = nil
        let elapsed = max(seconds, recorder.currentTime)
        recorder.stop()
        self.recorder = nil
        releaseSession()
        let duration = (try? AVAudioPlayer(contentsOf: recorder.url))?.duration ?? 0
        let size = (try? FileManager.default.attributesOfItem(atPath: recorder.url.path)[.size] as? NSNumber)?.intValue ?? 0
        let valid = duration.isFinite && duration > 0 && size > 0
        let atLimit = elapsed >= VoiceRecordState.maximum || duration >= VoiceRecordState.maximum - 0.1
        let kept = state.stopped(duration, ticket: state.ticket, valid: valid, minimum: minimum)
        (cancelling, lockProgress) = (false, 0)
        guard kept else {
            deleteFile()
            levels = []
            Toast.say(valid ? "That was too short. Hold longer to record, or tap." : "Nothing was recorded.")
            return false
        }
        if atLimit { Toast.say("Recording time limit reached.") }
        return true
    }

    /// A held release or the explicit send control transfers the file exactly once.
    func finish() -> OutFile? {
        if recording, !stopRecording() { return nil }
        guard reviewing, let file else { return nil }
        stopPlayback()
        let length = seconds, bars = Self.bars(levels)
        guard state.take() else { return nil }
        self.file = nil
        levels = []
        return OutFile(path: file.path, name: "Voice message.m4a", mime: "audio/mp4", shape: [Int(length.rounded(.up))] + bars, voice: true)
    }

    /// Cancels permission too; its eventual callback cannot revive this or touch a newer file.
    func discard() {
        permission?.cancel()
        permission = nil
        clock?.cancel()
        clock = nil
        recorder?.delegate = nil
        recorder?.stop()
        recorder = nil
        stopPlayback()
        releaseSession()
        deleteFile()
        state.clear()
        levels = []
        (cancelling, lockProgress) = (false, 0)
    }

    func togglePlayback() {
        guard callAllowsAudio, reviewing, let file, UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable else { return }
        if playing {
            pausePlayback()
            return
        }
        if awaitingCompletion { pausePlayback(rebuild: true) }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .spokenAudio)
            try session.setActive(true)
            ownsSession = true
            if preview == nil {
                preview = try AVAudioPlayer(contentsOf: file)
                preview?.delegate = self
            }
            guard let preview else { throw Engine.Refused(code: "sound") }
            guard preview.duration.isFinite, preview.duration > 0 else { throw Engine.Refused(code: "sound") }
            position = position >= preview.duration ? 0 : VoiceTimeline.time(position, duration: preview.duration)
            preview.currentTime = position
            guard preview.play() else { throw Engine.Refused(code: "sound") }
            playing = true
            watch()
        } catch { pausePlayback(rebuild: true); Toast.say("Couldn’t play the recording.") }
    }

    func seek(_ part: Double) {
        guard reviewing, part.isFinite else { return }
        if awaitingCompletion { pausePlayback(rebuild: true) }
        position = VoiceTimeline.seek(part, duration: seconds)
        preview?.currentTime = position
    }

    private func pausePlayback(rebuild: Bool = false, relinquish: Bool = false) {
        awaitingCompletion = false
        if let preview {
            clock?.cancel()
            clock = nil
            if preview.currentTime.isFinite, preview.currentTime != 0 || preview.isPlaying {
                position = VoiceTimeline.time(preview.currentTime, duration: seconds)
            }
            preview.pause()
            if rebuild {
                preview.delegate = nil
                preview.stop()
                self.preview = nil
            }
        }
        playing = false
        if relinquish { ownsSession = false } else { releaseSession() }
    }

    private func stopPlayback() {
        awaitingCompletion = false
        if preview != nil {
            clock?.cancel()
            clock = nil
            preview?.delegate = nil
            preview?.stop()
            preview = nil
        }
        (playing, position) = (false, 0)
        releaseSession()
    }

    private func releaseSession() {
        guard ownsSession else { return }
        ownsSession = false
        let session = AVAudioSession.sharedInstance()
        guard (session.category == .playback && session.mode == .spokenAudio)
                || (session.category == .playAndRecord && session.mode == .default) else { return }
        try? session.setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func deleteFile() {
        if let file { try? FileManager.default.removeItem(at: file) }
        file = nil
    }

    private func watch() {
        clock?.cancel()
        clock = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 100_000_000) } catch { return }
                guard !Task.isCancelled, let self else { return }
                if let recorder = self.recorder, self.recording {
                    let limited = self.state.heard(recorder.currentTime, ticket: self.state.ticket)
                    if !recorder.isRecording || limited { self.stop(); return }
                    recorder.updateMeters()
                    if self.levels.count < VoiceRecordState.sampleLimit {
                        self.levels.append(Int(max(0, min(1, (Double(recorder.averagePower(forChannel: 0)) + 50) / 45)) * 100))
                    }
                } else if let preview = self.preview, self.playing {
                    guard preview.isPlaying else {
                        self.pausePlayback()
                        self.awaitingCompletion = true
                        return
                    }
                    self.position = VoiceTimeline.time(preview.currentTime, duration: self.seconds)
                } else { return }
            }
        }
    }

    // A permission alert may briefly deactivate the app. A tap can await it; a held finger cannot.
    @objc private func resigned() {
        if pending && holding { discard() }
        else if recording { stop() }
        if preview != nil { pausePlayback() }
    }

    @objc private func activated() { startIfReady() }
    @objc private func backgrounded() { discard() }

    private func callBegan() {
        if recording { stop() } else if pending { discard() }
        pausePlayback(rebuild: true)
    }

    @objc private func interrupted(_ event: Notification) {
        guard (event.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue == AVAudioSession.InterruptionType.began.rawValue else { return }
        if recording { stop() } else if pending { discard() }
        pausePlayback(relinquish: true)
    }

    @objc private func routeChanged(_ event: Notification) {
        let reason = (event.userInfo?[AVAudioSessionRouteChangeReasonKey] as? NSNumber)?.uintValue
        let session = AVAudioSession.sharedInstance()
        if reason == AVAudioSession.RouteChangeReason.categoryChange.rawValue,
           ((recording && (session.category != .playAndRecord || session.mode != .default))
                || (preview != nil && (session.category != .playback || session.mode != .spokenAudio))) {
            // Another in-app sound/call took the session. Stopping ours must not deactivate its audio.
            ownsSession = false
            if recording { stop() }
            pausePlayback(relinquish: true)
            return
        }
        guard reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue
                || reason == AVAudioSession.RouteChangeReason.noSuitableRouteForCategory.rawValue else { return }
        if recording { stop() }
        pausePlayback()
    }

    @objc private func audioLost() {
        let hadRecording = showing
        discard()
        if hadRecording { Toast.say("The recording ended because audio became unavailable.") }
    }

    nonisolated func audioRecorderDidFinishRecording(_ recorder: AVAudioRecorder, successfully flag: Bool) {
        Task { @MainActor [weak self] in
            guard let self, self.recorder === recorder else { return }
            if flag { self.stop() } else { self.discard(); Toast.say("The recording could not be saved.") }
        }
    }

    nonisolated func audioRecorderEncodeErrorDidOccur(_ recorder: AVAudioRecorder, error: Error?) {
        Task { @MainActor [weak self] in
            guard let self, self.recorder === recorder else { return }
            self.discard()
            Toast.say("The recording could not be saved.")
        }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        Task { @MainActor [weak self] in
            guard let self, self.preview === player, self.playing || self.awaitingCompletion, !player.isPlaying else { return }
            if flag { self.stopPlayback() }
            else { self.pausePlayback(rebuild: true); Toast.say("Couldn’t play the recording.") }
        }
    }

    nonisolated func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        Task { @MainActor [weak self] in
            guard let self, self.preview === player else { return }
            self.pausePlayback(rebuild: true)
            Toast.say("Couldn’t play the recording.")
        }
    }

    static func bars(_ levels: [Int]) -> [Int] { VoiceRecordState.bars(levels) }
}

/// The bars of a sound, filled up to where it is.
struct Bars: View {
    let bars: [Int]
    let part: Double
    let color: Color
    var seek: ((Double) -> Void)?
    var duration = 0.0
    var accessibilityName = "Playback position"

    var body: some View {
        GeometryReader { space in
            Canvas { context, size in
                let step = 5.0, count = max(1, Int(size.width / step))
                for at in 0..<count {
                    let level = bars.isEmpty ? 0.12 : Double(bars[at * bars.count / count]) / 100
                    let height = max(3, level * size.height)
                    let bar = CGRect(x: Double(at) * step, y: (size.height - height) / 2, width: 3, height: height)
                    let heard = (Double(at) + 0.5) / Double(count) <= part
                    context.fill(Path(roundedRect: bar, cornerRadius: 1.5), with: .color(color.opacity(heard ? 1 : 0.4)))
                }
            }
            .frame(height: 30).frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 4).onChanged { seek?($0.location.x / space.size.width) }, including: seek == nil ? .none : .all)
        }
        .frame(height: seek == nil ? 30 : 44)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityName)
        .accessibilityValue(VoiceTimeline.value(part, duration: duration))
        .accessibilityHint("Swipe up or down to seek 10 seconds.")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment:
                if let next = VoiceTimeline.adjusted(part, duration: duration, forward: true) { seek?(next) }
            case .decrement:
                if let next = VoiceTimeline.adjusted(part, duration: duration, forward: false) { seek?(next) }
            @unknown default: break
            }
        }
        .accessibilityHidden(seek == nil)
    }
}

/// A voice message or other sound inside its bubble.
@MainActor struct VoiceBubble: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    @EnvironmentObject private var player: VoicePlayer
    @ObservedObject private var callMedia = CallMedia.shared
    @Environment(\.dynamicTypeSize) private var typeSize
    let message: Message
    let ink: Color
    @State private var facts: Media.Facts?
    @StateObject private var playback = VoicePlaybackRequest()
    @State private var visible = false
    @State private var appearance = UUID()

    private var mine: Bool { player.current == message.id }
    private var speed: String { player.speed == 1 ? "1×" : player.speed == 2 ? "2×" : "1.5×" }
    private var clock: String { Words.clock(mine ? max(0, player.length - player.at) : facts?.seconds ?? 0) }
    private var part: Double { mine && player.length > 0 ? player.at / player.length : 0 }
    private var allowed: Bool {
        !model.hidden && !model.accountBusy && !model.calls.active && model.media === media && model.player === player
            && UIApplication.shared.applicationState == .active && UIApplication.shared.isProtectedDataAvailable
    }

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: 6))
        HStack(spacing: 6) {
            Button(action: toggle) {
                Group {
                    if playback.loading { ProgressView().tint(ink).frame(width: 32, height: 32) } else {
                        Image(systemName: mine && player.playing ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 32))
                    }
                }
                .frame(width: 44, height: 44).contentShape(Rectangle())
            }
            .accessibilityLabel(mine && player.playing ? "Pause voice message" : "Play voice message")
            .accessibilityValue(playback.loading ? "Loading" : "")
            .disabled(playback.loading || !allowed)
            .disabled(callMedia.blocked)
            layout {
                Bars(bars: facts?.bars ?? [], part: part, color: ink,
                     seek: mine ? { if allowed, mine { player.seek($0) } } : nil,
                     duration: mine ? player.length : facts?.seconds ?? 0)
                    .frame(minWidth: 44, idealWidth: 130, maxWidth: 130)
                    .accessibilityIdentifier("voice-message-position")
                HStack(spacing: 4) {
                    if mine {
                        Button { player.faster() } label: {
                            Text(speed).font(.caption.bold()).padding(.horizontal, 6).padding(.vertical, 3)
                                .background(ink.opacity(0.18), in: Capsule())
                                .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                        }
                        .accessibilityLabel("Playback speed")
                        .accessibilityValue(speed)
                    }
                    Text(clock).font(.caption.monospacedDigit()).fixedSize()
                }
            }
        }
        .buttonStyle(.plain).foregroundStyle(ink)
        .task(id: "\(message.id)/\(media.version)/\(model.hidden)/\(model.accountBusy)") { await loadFacts() }
        .onAppear { visible = true; appearance = UUID() }
        .onDisappear { visible = false; cancelRequest() }
        .onChange(of: message) { _ in cancelRequest() }
        .onChange(of: model.accountGeneration) { _ in cancelRequest() }
        .onReceive(model.$accountBusy) { busy in if busy { cancelRequest() } }
        .onReceive(model.$hidden) { hidden in
            if hidden { cancelRequest(); if mine { player.stop() } }
        }
        .onChange(of: model.path) { _ in cancelRequest() }
        .onReceive(model.calls.$current) { call in
            if let call, !call.phase.ended { cancelRequest(); if mine { player.stop() } }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in cancelRequest() }
    }

    private func toggle() {
        guard visible, allowed, !playback.loading, let account = model.account else { return }
        let generation = model.accountGeneration, session = model.session, inbox = model.inbox
        let path = model.path, appearance = appearance
        let current = {
            visible && self.appearance == appearance && allowed && model.account == account
                && model.isCurrentAccount(generation) && model.session == session && model.inbox == inbox
                && model.path == path
        }
        if let file = media.here(message) { player.toggle(message.id, file); return }
        playback.start(message.id, player: player, current: current, file: { await media.file(message, quiet: true) })
    }

    /// A local duration can arrive before onAppear or during a call. Only playback needs
    /// audio focus and a visible row. A reaction on the same message keeps its waveform.
    private func loadFacts() async {
        let generation = model.accountGeneration
        guard !model.hidden, model.isCurrentAccount(generation), model.media === media else { return }
        let found = await media.facts(message)
        guard !Task.isCancelled, !model.hidden, model.isCurrentAccount(generation), model.media === media else { return }
        facts = found
    }

    private func cancelRequest() {
        appearance = UUID()
        playback.cancel()
    }
}
