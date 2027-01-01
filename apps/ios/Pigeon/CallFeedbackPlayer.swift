#if os(iOS)
import AudioToolbox
import AVFoundation
import Foundation

/// Foreground feedback only. This class never configures, activates, deactivates or routes
/// an audio session. CallAudio remains the sole owner of the voice session.
@MainActor final class CallFeedbackPlayer: CallFeedbackOutput {
    private let directory: URL
    private var kind: CallFeedbackKind?
    private var sound: SystemSoundID = 0
    private var soundURL: URL?
    private var ringback: AVAudioPlayer?

    init(directory: URL = FileManager.default.temporaryDirectory) { self.directory = directory }

    func start(_ kind: CallFeedbackKind) -> Bool {
        stop()
        self.kind = kind
        switch kind {
        case .incoming:
            // A failed sound still leaves the public vibration pulse available.
            prepareAlert()
            return true
        case .ringback:
            do {
                let player = try AVAudioPlayer(data: CallFeedbackTone.ringback)
                player.numberOfLoops = -1
                player.volume = 0.35
                guard player.play() else { self.kind = nil; return false }
                ringback = player
                return true
            } catch { self.kind = nil; return false }
        }
    }

    func pulseIncoming() {
        guard kind == .incoming else { return }
        if sound != 0 { AudioServicesPlaySystemSound(sound) }
        // iOS applies the user's vibration settings and supported hardware. A single
        // system vibration already in progress cannot be cancelled by public APIs.
        AudioServicesPlayAlertSound(kSystemSoundID_Vibrate)
    }

    func stop() {
        kind = nil
        ringback?.stop(); ringback = nil
        if sound != 0 { AudioServicesDisposeSystemSoundID(sound); sound = 0 }
        if let soundURL { try? FileManager.default.removeItem(at: soundURL) }
        soundURL = nil
    }

    private func prepareAlert() {
        let url = directory.appendingPathComponent("pigeon-call-feedback-\(UUID().uuidString).wav")
        var next: SystemSoundID = 0
        do { try CallFeedbackTone.incoming.write(to: url, options: .atomic) } catch { return }
        guard AudioServicesCreateSystemSoundID(url as CFURL, &next) == noErr else {
            if next != 0 { AudioServicesDisposeSystemSoundID(next) }
            try? FileManager.default.removeItem(at: url)
            return
        }
        // A UI sound uses the Ring/Silent switch and the user's alert volume.
        // Do not fall back to AVAudioPlayer, which could bypass silent mode in a call session.
        var obeySettings: UInt32 = 1
        let status = AudioServicesSetProperty(kAudioServicesPropertyIsUISound, UInt32(MemoryLayout<SystemSoundID>.size),
                                             &next, UInt32(MemoryLayout<UInt32>.size), &obeySettings)
        guard status == noErr else {
            AudioServicesDisposeSystemSoundID(next)
            try? FileManager.default.removeItem(at: url)
            return
        }
        sound = next; soundURL = url
    }

    deinit {
        if sound != 0 { AudioServicesDisposeSystemSoundID(sound) }
        if let soundURL { try? FileManager.default.removeItem(at: soundURL) }
    }
}
#endif
