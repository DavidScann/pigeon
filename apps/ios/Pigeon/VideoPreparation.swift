import Foundation

/// Decisions and result checks shared by the AVFoundation adapter and offline host tests.
enum VideoPreparation {
    // Android VideoRules bounds, with the existing iOS 720p/30 fps send size for a remux.
    static let sourceBytes: Int64 = 4_000_000_000
    static let sourceSeconds = 30.0 * 60
    static let durationSlack = 0.5

    enum Attempt: Equatable, CaseIterable { case remux, export720, export540, export480 }
    enum Codec: Equatable { case h264, aac, other }

    struct Transform: Equatable {
        var a = 1.0, b = 0.0, c = 0.0, d = 1.0, tx = 0.0, ty = 0.0

        var orthogonal: Bool {
            let values = [a, b, c, d, tx, ty]
            return values.allSatisfy { $0.isFinite }
                && [a, b, c, d].allSatisfy { abs($0.rounded() - $0) < 0.0001 && abs($0) <= 1.0001 }
                && abs(a * a + b * b - 1) < 0.0001 && abs(c * c + d * d - 1) < 0.0001
                && abs(a * c + b * d) < 0.0001 && abs(tx) <= 16_384 && abs(ty) <= 16_384
        }

        func agrees(with other: Transform) -> Bool {
            zip([a, b, c, d, tx, ty], [other.a, other.b, other.c, other.d, other.tx, other.ty])
                .allSatisfy { abs($0 - $1) < 0.01 }
        }
    }

    struct Video {
        var codec: Codec = .other
        var width = 0.0, height = 0.0, fps = 0.0
        var start = 0.0, seconds = 0.0
        var transform = Transform()
        /// One ordinary 8-bit AVC description; no HDR, encryption or unusual format changes.
        var ordinary = false
        var hdr = false

        var shown: (width: Double, height: Double) {
            (abs(transform.a) * width + abs(transform.c) * height,
             abs(transform.b) * width + abs(transform.d) * height)
        }
    }

    struct Audio {
        var codec: Codec = .other
        var channels = 0
        var sampleRate = 0.0, bitRate = 0.0
        var start = 0.0, seconds = 0.0
    }

    struct Facts {
        var bytes: Int64 = 0
        var seconds = 0.0
        var videos: [Video] = []
        var audios: [Audio] = []
        var extraTracks = 0
        var protected = false
    }

    static func canRemux(_ source: Facts, most: Int) -> Bool {
        guard most > 0, source.bytes > 0, source.bytes <= sourceBytes,
              source.bytes <= Int64(most) - Int64(most) / 50,
              source.seconds.isFinite, source.seconds > 0, source.seconds <= sourceSeconds,
              !source.protected, source.videos.count == 1, source.audios.count <= 1,
              let video = source.videos.first, video.codec == .h264, video.ordinary, !video.hdr,
              pictureIsValid(video), video.width <= 1280, video.height <= 1280,
              video.width * video.height <= 1280 * 720,
              video.fps.isFinite, video.fps > 0, video.fps <= 30.01,
              timeIsValid(video.start, video.seconds, in: source.seconds) else { return false }
        if let audio = source.audios.first {
            guard audio.codec == .aac, (1...2).contains(audio.channels),
                  audio.sampleRate.isFinite, (8_000...48_000).contains(audio.sampleRate),
                  audio.bitRate.isFinite, audio.bitRate > 0, audio.bitRate <= 192_000,
                  timeIsValid(audio.start, audio.seconds, in: source.seconds) else { return false }
        }
        return true
    }

    static func plan(_ source: Facts, most: Int) -> [Attempt] {
        (canRemux(source, most: most) ? [.remux] : []) + [.export720, .export540, .export480]
    }

    static func accepts(_ made: Facts, from source: Facts, attempt: Attempt, most: Int) -> Bool {
        guard most > 0, made.bytes > 0, made.bytes <= Int64(most), !made.protected,
              made.extraTracks == 0, made.videos.count == 1, made.audios.count == min(1, source.audios.count),
              source.seconds.isFinite, source.seconds > 0, made.seconds.isFinite, made.seconds > 0,
              sameTime(made.seconds, source.seconds),
              let video = made.videos.first, let original = source.videos.first,
              video.codec == .h264, !video.hdr, pictureIsValid(video),
              timeIsValid(video.start, video.seconds, in: made.seconds),
              sameStart(video.start, original.start), sameTime(video.seconds, original.seconds) else { return false }
        let shown = video.shown, before = original.shown
        guard before.width.isFinite, before.height.isFinite, before.width > 0, before.height > 0,
              abs(shown.width / shown.height - before.width / before.height) <= max(0.01, before.width / before.height * 0.015) else { return false }
        if let audio = made.audios.first, let originalAudio = source.audios.first {
            guard audio.codec == .aac, audio.channels > 0, audio.channels <= 2,
                  audio.sampleRate.isFinite, (8_000...48_000).contains(audio.sampleRate),
                  timeIsValid(audio.start, audio.seconds, in: made.seconds),
                  sameStart(audio.start, originalAudio.start), sameTime(audio.seconds, originalAudio.seconds) else { return false }
        }
        if attempt == .remux {
            return canRemux(source, most: most) && video.ordinary
                && abs(video.width - original.width) < 0.01 && abs(video.height - original.height) < 0.01
                && video.transform.agrees(with: original.transform)
        }
        return max(shown.width, shown.height) <= 1280.01 && shown.width * shown.height <= 1280 * 720 + 1280
    }

    /// Failed, oversized or truncated remuxes receive the same preset fallbacks as other inputs.
    /// The adapter removes partial output before every attempt and on every terminal failure.
    static func run(_ source: Facts, most: Int, discard: () -> Void,
                    attempt: (Attempt) async throws -> Facts?) async throws -> Facts? {
        var kept = false
        defer { if !kept { discard() } }
        try Task.checkCancellation()
        guard most > 0, !source.protected, source.seconds.isFinite, source.seconds > 0,
              !source.videos.isEmpty else { return nil }
        for next in plan(source, most: most) {
            try Task.checkCancellation()
            discard()
            do {
                guard let made = try await attempt(next) else { continue }
                try Task.checkCancellation()
                guard accepts(made, from: source, attempt: next, most: most) else { continue }
                kept = true
                return made
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                // An unsupported passthrough or failed encoder may work with the next preset.
            }
        }
        try Task.checkCancellation()
        return nil
    }

    private static func pictureIsValid(_ video: Video) -> Bool {
        video.width.isFinite && video.height.isFinite && video.width >= 2 && video.height >= 2
            && video.width <= 16_384 && video.height <= 16_384 && video.transform.orthogonal
    }

    private static func timeIsValid(_ start: Double, _ seconds: Double, in duration: Double) -> Bool {
        start.isFinite && start >= 0 && seconds.isFinite && seconds > 0 && start + seconds <= duration + durationSlack
    }

    private static func sameTime(_ lhs: Double, _ rhs: Double) -> Bool {
        // Half a second must not permit most of a short clip to disappear.
        lhs.isFinite && rhs.isFinite && abs(lhs - rhs) <= min(durationSlack, max(0.02, rhs * 0.02))
    }

    private static func sameStart(_ lhs: Double, _ rhs: Double) -> Bool {
        lhs.isFinite && rhs.isFinite && abs(lhs - rhs) <= 0.05
    }
}
