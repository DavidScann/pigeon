import AVFoundation
import SwiftUI
import UIKit

/// Plays one voice message at a time, wherever it is shown.
@MainActor final class VoicePlayer: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published private(set) var current: String?
    @Published private(set) var playing = false
    @Published private(set) var at = 0.0
    @Published private(set) var length = 0.0
    @Published private(set) var speed: Float = 1
    private var player: AVAudioPlayer?
    private var clock: Task<Void, Never>?

    func toggle(_ id: String, _ file: URL) {
        if current == id, let player {
            if playing { player.pause(); playing = false; clock?.cancel() } else { player.play(); playing = true; watch() }
            return
        }
        stop()
        do {
            try AVAudioSession.sharedInstance().setCategory(.playback, mode: .spokenAudio)
            try AVAudioSession.sharedInstance().setActive(true)
            let player = try AVAudioPlayer(contentsOf: file)
            player.enableRate = true
            player.rate = speed
            player.delegate = self
            guard player.play() else { throw Engine.Refused(code: "sound") }
            (self.player, current, playing, at, length) = (player, id, true, 0, player.duration)
            watch()
        } catch { Toast.say("This iPhone can’t play this voice message.") }
    }

    func seek(_ part: Double) {
        guard let player else { return }
        player.currentTime = min(max(0, part), 0.999) * player.duration
        at = player.currentTime
    }

    func faster() {
        speed = speed == 1 ? 1.5 : speed == 1.5 ? 2 : 1
        player?.rate = speed
    }

    func stop() {
        clock?.cancel()
        player?.stop()
        guard current != nil else { return }
        (player, current, playing, at, length) = (nil, nil, false, 0, 0)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func watch() {
        clock?.cancel()
        clock = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 50_000_000)
                guard let self, let player = self.player, self.playing else { return }
                self.at = player.currentTime
            }
        }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) { Task { @MainActor in self.stop() } }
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
    private var notifications: [NSObjectProtocol] = []

    var seconds: Double { state.seconds }
    var recording: Bool { state.recording }
    var showing: Bool { state.showing }
    var holding: Bool { state.holding }
    var reviewing: Bool { state.phase == .review }
    var pending: Bool { state.phase == .permission || state.phase == .ready }

    override init() {
        super.init()
        let events = NotificationCenter.default
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification, UIApplication.didBecomeActiveNotification,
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
        if ownsSession { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
    }

    /// Reserves this attempt synchronously, before asking permission. Rapid taps cannot queue several starts.
    func start(at file: URL, mode: VoiceRecordState.Mode = .handsFree) {
        guard UIApplication.shared.applicationState == .active, let ticket = state.begin(mode) else { return }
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
        guard reviewing, let file, UIApplication.shared.applicationState == .active else { return }
        if playing {
            preview?.pause()
            playing = false
            clock?.cancel()
            releaseSession()
            return
        }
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
            if preview.currentTime >= preview.duration { preview.currentTime = 0 }
            guard preview.play() else { throw Engine.Refused(code: "sound") }
            playing = true
            watch()
        } catch { stopPlayback(); Toast.say("Couldn’t play the recording.") }
    }

    func seek(_ part: Double) {
        guard reviewing, let preview, part.isFinite else { return }
        preview.currentTime = min(max(0, part), 0.999) * preview.duration
        position = preview.currentTime
    }

    private func stopPlayback() {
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
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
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
                    self.position = preview.currentTime
                } else { return }
            }
        }
    }

    // A permission alert may briefly deactivate the app. A tap can await it; a held finger cannot.
    @objc private func resigned() {
        if pending && holding { discard() }
        else if recording { stop() }
        if preview != nil { stopPlayback() }
    }

    @objc private func activated() { startIfReady() }
    @objc private func backgrounded() { discard() }

    @objc private func interrupted(_ event: Notification) {
        guard (event.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue == AVAudioSession.InterruptionType.began.rawValue else { return }
        if recording { stop() } else if pending { discard() }
        stopPlayback()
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
            stopPlayback()
            return
        }
        guard reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue
                || reason == AVAudioSession.RouteChangeReason.noSuitableRouteForCategory.rawValue else { return }
        if recording { stop() }
        stopPlayback()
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
            guard let self, self.preview === player else { return }
            self.stopPlayback()
        }
    }

    nonisolated func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        Task { @MainActor [weak self] in
            guard let self, self.preview === player else { return }
            self.stopPlayback()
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
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 4).onChanged { seek?($0.location.x / space.size.width) }, including: seek == nil ? .none : .all)
        }
        .frame(height: 30)
        .accessibilityHidden(true)
    }
}

/// A voice message or other sound inside its bubble.
struct VoiceBubble: View {
    @EnvironmentObject private var media: Media
    @EnvironmentObject private var player: VoicePlayer
    let message: Message
    let ink: Color
    @State private var facts: Media.Facts?
    @State private var loading = false

    private var mine: Bool { player.current == message.id }
    private var speed: String { player.speed == 1 ? "1×" : player.speed == 2 ? "2×" : "1.5×" }
    private var clock: String { Words.clock(mine ? max(0, player.length - player.at) : facts?.seconds ?? 0) }
    private var part: Double { mine && player.length > 0 ? player.at / player.length : 0 }

    var body: some View {
        HStack(spacing: 10) {
            Button(action: toggle) {
                if loading { ProgressView().tint(ink).frame(width: 32, height: 32) } else {
                    Image(systemName: mine && player.playing ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 32))
                }
            }
            .accessibilityLabel(mine && player.playing ? "Pause voice message" : "Play voice message")
            Bars(bars: facts?.bars ?? [], part: part, color: ink, seek: mine ? { player.seek($0) } : nil)
                .frame(width: 130)
            if mine {
                Button { player.faster() } label: {
                    Text(speed).font(.caption.bold()).frame(minWidth: 30, minHeight: 24)
                        .background(ink.opacity(0.18), in: Capsule())
                }
                .accessibilityLabel("Speed")
            }
            Text(clock).font(.caption.monospacedDigit())
        }
        .buttonStyle(.plain).foregroundStyle(ink)
        .task(id: media.version) { if facts == nil || facts?.seconds == 0 { facts = await media.facts(message) } }
    }

    private func toggle() {
        if mine, let file = media.here(message) { player.toggle(message.id, file); return }
        loading = true
        Task {
            if let file = await media.file(message) { player.toggle(message.id, file) }
            loading = false
        }
    }
}
