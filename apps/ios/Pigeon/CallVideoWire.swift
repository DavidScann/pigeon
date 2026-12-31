import Foundation

/// The direct-call picture contract, shared by the C bridge and the native video pipeline.
/// `show` takes one Annex-B H.264 access unit (SPS/PPS before each IDR), without a header.
/// `seen` returns [u64 ticks90k LE, u32 flags LE, u32 reserved=0 LE, Annex-B access unit].
/// Flag 0 is `fresh`; flag 1 is `whole` (nothing before this picture was lost).
/// Zero means no picture. A return value larger than capacity means a whole picture was
/// discarded: the bridge must never truncate it. Only the empty/direct Rust track is read.
enum CallVideoWire {
    static let headerSize = 16
    static let maximumPictureSize = 1 << 20
    static let capacity = headerSize + maximumPictureSize

    enum Invalid: Error, Equatable { case header, picture, nalu, length }

    struct Picture: Equatable {
        let ticks90k: UInt64
        let fresh: Bool
        let whole: Bool
        let bytes: Data
    }

    static func picture(_ bytes: Data) throws -> Picture {
        let bytes = [UInt8](bytes)
        guard bytes.count > headerSize, bytes.count <= capacity else { throw Invalid.picture }
        let flags = readLE(bytes, 8, count: 4)
        guard flags & ~UInt64(3) == 0, readLE(bytes, 12, count: 4) == 0 else { throw Invalid.header }
        return Picture(ticks90k: readLE(bytes, 0, count: 8), fresh: flags & 1 != 0,
                       whole: flags & 2 != 0, bytes: Data(bytes[headerSize...]))
    }

    private static func readLE(_ bytes: [UInt8], _ at: Int, count: Int) -> UInt64 {
        (0..<count).reduce(0) { $0 | UInt64(bytes[at + $1]) << ($1 * 8) }
    }

    /// Splits both Android's three-byte start codes and four-byte start codes. An entire
    /// access unit is required; RTP packet reassembly belongs to the existing Rust transport.
    static func nalus(_ data: Data) throws -> [Data] {
        guard !data.isEmpty, data.count <= maximumPictureSize else { throw Invalid.picture }
        let bytes = [UInt8](data)
        var starts: [(at: Int, size: Int)] = []
        var at = 0
        while at + 2 < bytes.count {
            if bytes[at] == 0, bytes[at + 1] == 0 {
                if bytes[at + 2] == 1 { starts.append((at, 3)); at += 3; continue }
                if at + 3 < bytes.count, bytes[at + 2] == 0, bytes[at + 3] == 1 {
                    starts.append((at, 4)); at += 4; continue
                }
            }
            at += 1
        }
        guard let first = starts.first, bytes[..<first.at].allSatisfy({ $0 == 0 }) else { throw Invalid.nalu }
        // Keep malicious streams from allocating one array per few bytes.
        guard starts.count <= 512 else { throw Invalid.nalu }
        var result: [Data] = []
        for index in starts.indices {
            let begin = starts[index].at + starts[index].size
            var end = index + 1 < starts.count ? starts[index + 1].at : bytes.count
            // Annex B trailing_zero_8bits are not part of the NAL unit.
            while end > begin, bytes[end - 1] == 0 { end -= 1 }
            guard begin < end else { throw Invalid.nalu }
            let kind = bytes[begin] & 31
            guard bytes[begin] & 0x80 == 0, (1...23).contains(kind) else { throw Invalid.nalu }
            result.append(Data(bytes[begin..<end]))
        }
        return result
    }

    /// VideoToolbox takes big-endian NAL lengths, rather than Annex B start codes.
    static func avcc(_ nalus: [Data], lengthSize: Int = 4) throws -> Data {
        guard [1, 2, 4].contains(lengthSize), !nalus.isEmpty, nalus.count <= 512 else { throw Invalid.length }
        let largest = lengthSize == 4 ? UInt64(UInt32.max) : (UInt64(1) << (lengthSize * 8)) - 1
        var result = Data()
        for nalu in nalus {
            guard !nalu.isEmpty, nalu.count <= maximumPictureSize, UInt64(nalu.count) <= largest,
                  result.count <= maximumPictureSize - lengthSize - nalu.count else { throw Invalid.length }
            for byte in (0..<lengthSize).reversed() { result.append(UInt8(truncatingIfNeeded: nalu.count >> (byte * 8))) }
            result.append(nalu)
        }
        return result
    }

    /// Converts all NALs, including multi-slice frames, and adds the encoder's current
    /// parameter sets on IDR frames. No decoder state or container header crosses the bridge.
    static func annexB(_ data: Data, lengthSize: Int, parameterSets: [Data] = []) throws -> Data {
        guard [1, 2, 4].contains(lengthSize), !data.isEmpty, data.count <= maximumPictureSize else { throw Invalid.length }
        let bytes = [UInt8](data)
        var units: [Data] = []
        var at = 0
        while at < bytes.count {
            guard at <= bytes.count - lengthSize, units.count < 512 else { throw Invalid.length }
            var size = 0
            for byte in 0..<lengthSize { size = (size << 8) | Int(bytes[at + byte]) }
            at += lengthSize
            guard size > 0, size <= bytes.count - at else { throw Invalid.length }
            let kind = bytes[at] & 31
            guard bytes[at] & 0x80 == 0, (1...23).contains(kind) else { throw Invalid.nalu }
            units.append(Data(bytes[at..<(at + size)]))
            at += size
        }
        let idr = units.contains { $0.first.map { $0 & 31 == 5 } ?? false }
        var result = Data()
        for unit in (idr ? parameterSets : []) + units {
            guard !unit.isEmpty, unit.count <= maximumPictureSize - 4,
                  result.count <= maximumPictureSize - 4 - unit.count else { throw Invalid.picture }
            result.append(contentsOf: [0, 0, 0, 1])
            result.append(unit)
        }
        return result
    }
}

/// Mirrors Android's 80% bitrate headroom, 10% update threshold and 25% size hysteresis.
struct CallVideoRatePolicy {
    private(set) var rate = 600_000
    private(set) var tier = 1

    mutating func update(_ estimate: UInt32) {
        let next = estimate == 0 ? 600_000 : Int(max(100_000, min(2_500_000, UInt64(estimate) * 4 / 5)))
        var fits = 0
        for (index, threshold) in [(1, 400_000), (2, 1_100_000)] {
            if next >= threshold * (index > tier ? 5 : 4) / 4 { fits = index }
        }
        if fits != tier || abs(next - rate) * 10 >= rate { rate = next }
        tier = fits
    }

    func size(portrait: Bool) -> (width: Int32, height: Int32) {
        let sizes: [(Int32, Int32)] = [(368, 640), (544, 960), (720, 1280)]
        let size = sizes[tier]
        return portrait ? size : (size.1, size.0)
    }
}

/// One monotonic clock for the entire call, including camera toggles, flips and rotation.
struct CallVideoClock {
    private var origin: UInt64?
    private var previous: UInt64 = 0

    mutating func ticks(nanoseconds: UInt64) -> UInt64 {
        if origin == nil { origin = nanoseconds }
        let elapsed = nanoseconds >= origin! ? nanoseconds - origin! : 0
        let next = elapsed / 1_000_000_000 * 90_000 + elapsed % 1_000_000_000 * 90_000 / 1_000_000_000
        previous = max(next, previous + 1)
        return previous
    }
}

/// After a gap or decoder error, skip dependent pictures until a complete IDR arrives.
struct CallVideoContinuity {
    private(set) var waiting = true
    private var lastRequest: UInt64?

    mutating func lost() { waiting = true }

    mutating func accepts(_ picture: CallVideoWire.Picture, idr: Bool) -> Bool {
        // `whole` describes continuity before this picture, not damage inside a fresh IDR.
        if picture.fresh && idr { waiting = false }
        else if !picture.whole { waiting = true }
        return !waiting
    }

    mutating func shouldRequest(at milliseconds: UInt64) -> Bool {
        guard waiting else { return false }
        if let lastRequest, milliseconds >= lastRequest, milliseconds - lastRequest < 500 { return false }
        lastRequest = milliseconds
        return true
    }
}
