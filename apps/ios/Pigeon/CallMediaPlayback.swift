#if os(iOS)
import AVFoundation
import Foundation

/// Detaches even a player retained by native playback controls when a call takes audio.
@MainActor final class CallMediaPlayback {
    private weak var player: AVPlayer?
    private var observer: NSObjectProtocol?
    private var generation: UInt64 = 0

    init() {
        observer = NotificationCenter.default.addObserver(forName: CallMedia.blockedNotification, object: nil, queue: nil) { [weak self] _ in
            // The coordinator posts only on MainActor; stop before call audio is configured.
            MainActor.assumeIsolated { self?.stop() }
        }
    }

    deinit {
        if let observer { NotificationCenter.default.removeObserver(observer) }
    }

    @discardableResult func prepare(_ player: AVPlayer, ticket: UInt64) -> Bool {
        guard CallMedia.shared.permits(ticket) else { silence(player); return false }
        stop()
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        self.player = player
        generation = ticket
        return true
    }

    func play() {
        guard CallMedia.shared.permits(generation) else { stop(); return }
        player?.play()
    }

    func stop() {
        if let player { silence(player) }
        player = nil
    }

    private func silence(_ player: AVPlayer) {
        player.isMuted = true
        player.pause()
        player.replaceCurrentItem(with: nil)
    }
}
#endif
