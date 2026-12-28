import AVFoundation
import SwiftUI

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

/// Records a voice message, with the bars that go along with it.
@MainActor final class Recorder: ObservableObject {
    @Published private(set) var seconds = 0.0
    @Published private(set) var levels: [Int] = []
    @Published private(set) var recording = false
    private var recorder: AVAudioRecorder?
    private var clock: Task<Void, Never>?

    func start(at file: URL) async {
        guard await withCheckedContinuation({ next in AVAudioSession.sharedInstance().requestRecordPermission { next.resume(returning: $0) } }) else {
            Toast.say("Turn on the microphone for Pigeon in Settings to record.")
            return
        }
        do {
            try AVAudioSession.sharedInstance().setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .allowBluetoothHFP])
            try AVAudioSession.sharedInstance().setActive(true)
            let recorder = try AVAudioRecorder(url: file, settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000,
                AVNumberOfChannelsKey: 1, AVEncoderBitRateKey: 64_000])
            recorder.isMeteringEnabled = true
            guard recorder.record(forDuration: 300) else { throw Engine.Refused(code: "sound") }
            (self.recorder, seconds, levels, recording) = (recorder, 0, [], true)
        } catch { Toast.say("Couldn’t start recording."); return }
        clock = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 100_000_000)
                guard let self, let recorder = self.recorder, recorder.isRecording else { return }
                recorder.updateMeters()
                self.seconds = recorder.currentTime
                self.levels.append(Int(max(0, min(1, (Double(recorder.averagePower(forChannel: 0)) + 50) / 45)) * 100))
            }
        }
    }

    /// Ends the recording. Nil when there is nothing worth sending.
    func finish() -> OutFile? {
        guard let recorder else { return nil }
        let length = max(seconds, recorder.currentTime)
        let bars = Self.bars(levels)
        end()
        guard length >= 0.5 else { try? FileManager.default.removeItem(at: recorder.url); return nil }
        return OutFile(path: recorder.url.path, name: "Voice message.m4a", mime: "audio/mp4", shape: [Int(length.rounded(.up))] + bars, voice: true)
    }

    func discard() {
        let file = recorder?.url
        end()
        if let file { try? FileManager.default.removeItem(at: file) }
    }

    private func end() {
        clock?.cancel()
        recorder?.stop()
        (recorder, recording) = (nil, false)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// The loudest of each of 64 stretches, against the loudest of all.
    static func bars(_ levels: [Int]) -> [Int] {
        guard !levels.isEmpty else { return [] }
        let most = max(1, levels.max()!), count = min(64, levels.count)
        return (0..<count).map { at in
            let from = at * levels.count / count, to = max(from + 1, (at + 1) * levels.count / count)
            return levels[from..<to].max()! * 100 / most
        }
    }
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
