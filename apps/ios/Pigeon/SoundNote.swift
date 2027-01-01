import Foundation

/// Android's encrypted sound-file policy. The file route keeps its larger allowance if this fails.
enum SoundNote {
    static let mostBytes = 8 * 1024 * 1024
    static let bestRate = 128_000, leastRate = 48_000
    static let maximumSeconds = Double(mostBytes) * 8 * 0.95 / Double(leastRate)
    static let bufferFrames = 4_096
    static let timeTolerance = 0.25

    struct Plan: Equatable, Sendable {
        let seconds: Double
        let sampleRate, channels, bitRate, mostBytes: Int
    }

    /// Leave five percent for the MP4 container; never accept an invalid or unbounded timeline.
    static func plan(seconds: Double, sampleRate: Double, channels: Int, most: Int) -> Plan? {
        guard seconds.isFinite, seconds > 0, seconds <= maximumSeconds,
              sampleRate.isFinite, (8_000...384_000).contains(sampleRate), (1...32).contains(channels), most > 0 else { return nil }
        let cap = min(most, mostBytes)
        let fitting = Double(cap) * 8 * 0.95 / seconds
        guard fitting >= Double(leastRate) else { return nil }
        let channels = channels == 2 ? 2 : 1
        let rate = min(channels == 1 ? 96_000 : bestRate, Int(min(Double(bestRate), fitting)))
        // Both rates support AAC-LC at the allowed bitrates, including low-rate source recordings.
        return Plan(seconds: seconds, sampleRate: sampleRate >= 48_000 ? 48_000 : 44_100,
                    channels: channels, bitRate: rate, mostBytes: cap)
    }

    static func name(_ original: String) -> String {
        let clean = original.components(separatedBy: CharacterSet(charactersIn: "/\\:\0").union(.controlCharacters)).joined(separator: "_")
        let base = (clean as NSString).deletingPathExtension.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return String((base.isEmpty ? "Audio" : base).suffix(196)) + ".m4a"
    }

    static func accepts(seconds: Double, bytes: Int, plan: Plan) -> Bool {
        seconds.isFinite && seconds > 0 && bytes > 0 && bytes <= plan.mostBytes
            && abs(seconds - plan.seconds) <= timeTolerance
    }

    /// RMS for each tenth of a second, averaged into at most 64 bars, with Android's silence floor.
    /// At either output rate the time cap keeps fewer than 14,000 levels, whatever the source size.
    struct Shape {
        private let rate, step: Int
        private let frameLimit: Int64
        private var frames: Int64 = 0
        private var within = 0
        private var power = 0.0
        private var levels: [Double] = []

        init(sampleRate: Int) {
            rate = max(1, min(48_000, sampleRate))
            step = max(1, rate / 10)
            frameLimit = Int64((Double(rate) * maximumSeconds).rounded(.down))
        }

        @discardableResult mutating func add(_ sample: Float) -> Bool {
            guard sample.isFinite, frames < frameLimit else { return false }
            let value = Double(min(1, max(-1, sample)))
            power += value * value
            frames += 1
            within += 1
            if within == step { close() }
            return true
        }

        private mutating func close() {
            levels.append(sqrt(power / Double(within)))
            power = 0
            within = 0
        }

        mutating func finished() -> [Int] {
            guard frames > 0 else { return [] }
            if within > 0 { close() }
            let count = min(64, levels.count)
            var means = [Double](repeating: 0, count: count)
            for bar in 0..<count {
                let from = bar * levels.count / count, to = (bar + 1) * levels.count / count
                for index in from..<to { means[bar] += levels[index] / Double(to - from) }
            }
            let peak = max(330.0 / 32_768, means.max() ?? 0)
            return [Int((frames + Int64(rate) - 1) / Int64(rate))] + means.map { Int(($0 * 100 / peak).rounded()) }
        }
    }
}
