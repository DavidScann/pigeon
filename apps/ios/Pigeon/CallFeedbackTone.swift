import Foundation

/// Locally synthesized signaling tones; no private iOS sounds or downloaded assets.
enum CallFeedbackTone {
    static let rate = 16_000
    static let incoming = wave(seconds: 0.36) { time in
        let local: Double
        if time < 0.12 { local = time }
        else if time >= 0.21 && time < 0.33 { local = time - 0.21 }
        else { return 0 }
        return 0.28 * sin(2 * .pi * 880 * time) * envelope(local, duration: 0.12)
    }
    // A familiar telephone cadence, played through the call's existing route.
    static let ringback = wave(seconds: 6) { time in
        guard time < 2 else { return 0 }
        return 0.18 * (sin(2 * .pi * 440 * time) + sin(2 * .pi * 480 * time)) * envelope(time, duration: 2)
    }

    private static func envelope(_ time: Double, duration: Double) -> Double {
        max(0, min(1, min(time, duration - time) / 0.01))
    }

    private static func wave(seconds: Double, sample: (Double) -> Double) -> Data {
        let count = Int(seconds * Double(rate)), size = count * 2
        var data = Data(capacity: 44 + size)
        func text(_ value: String) { data.append(contentsOf: value.utf8) }
        func u16(_ value: UInt16) {
            data.append(UInt8(truncatingIfNeeded: value)); data.append(UInt8(truncatingIfNeeded: value >> 8))
        }
        func u32(_ value: Int) {
            for shift in stride(from: 0, to: 32, by: 8) { data.append(UInt8(truncatingIfNeeded: value >> shift)) }
        }
        text("RIFF"); u32(36 + size); text("WAVEfmt "); u32(16)
        u16(1); u16(1); u32(rate); u32(rate * 2); u16(2); u16(16)
        text("data"); u32(size)
        for index in 0..<count {
            let value = Int16((max(-1, min(1, sample(Double(index) / Double(rate)))) * Double(Int16.max)).rounded())
            u16(UInt16(bitPattern: value))
        }
        return data
    }
}
