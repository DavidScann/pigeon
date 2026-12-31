import Foundation

/// Detect the two voice containers the existing encrypted uploader accepts. Extensions alone cannot choose voice.
enum ForwardVoice {
    struct Format: Equatable { let ending, mime: String }
    static func format(_ head: Data) -> Format? {
        let bytes = [UInt8](head)
        if bytes.count >= 36, bytes.starts(with: Array("OggS".utf8)), bytes[4] == 0 {
            let segments = Int(bytes[26]), start = 27 + segments
            if segments > 0, bytes.count >= start + 19, bytes[27] >= 19,
               Array(bytes[start..<start + 8]) == Array("OpusHead".utf8) {
                return Format(ending: "ogg", mime: "audio/ogg; codecs=opus")
            }
        }
        if bytes.count >= 12, Array(bytes[4..<8]) == Array("ftyp".utf8) { return Format(ending: "m4a", mime: "audio/mp4") }
        return nil
    }

    static func shape(seconds: Double, bars: [Int]) -> [Int] {
        let seconds = seconds.isFinite ? max(0, min(seconds, Double(UInt32.max))) : 0
        return [Int(seconds)] + bars.prefix(256).map { max(0, min(100, $0)) }
    }
}
