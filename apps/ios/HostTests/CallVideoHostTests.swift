import Foundation

// Build with CallVideoWire.swift and CallVideoTransport.swift; no Apple SDK, device,
// account, network or Rust library is needed. An optional argument is a synthetic
// Annex-B .h264 file, and a second argument writes its normalized round trip.
@main struct CallVideoHostTests {
    static func main() throws {
        let test = Checks()
        try wire(test)
        try h264(test)
        policy(test)
        continuity(test)
        transport(test)
        try synthetic(test)
        print("CallVideo: \(test.count) checks passed")
    }

    private static let sps = Data([0x67, 0x42, 0, 0x1f, 0x80])
    private static let pps = Data([0x68, 0xce, 0x80])
    private static let idr = Data([0x65, 0x88, 0x84, 0x80])
    private static let delta = Data([0x41, 0x9a, 0x80])

    private static func packet(_ payload: Data, ticks: UInt64 = 123_456_789, flags: UInt32 = 3) -> Data {
        var result = Data()
        for byte in 0..<8 { result.append(UInt8(truncatingIfNeeded: ticks >> (8 * byte))) }
        for byte in 0..<4 { result.append(UInt8(truncatingIfNeeded: flags >> (8 * byte))) }
        result.append(contentsOf: [0, 0, 0, 0])
        result.append(payload)
        return result
    }

    private static func rejects(_ test: Checks, _ title: String, _ body: () throws -> Void) {
        do { try body(); test.check(false, title) } catch { test.check(true, title) }
    }

    private static func wire(_ test: Checks) throws {
        let body = Data([0, 0, 0, 1]) + idr
        let parsed = try CallVideoWire.picture(packet(body))
        test.check(parsed.ticks90k == 123_456_789 && parsed.fresh && parsed.whole && parsed.bytes == body, "receive metadata")
        for flags in UInt32(0)...3 {
            let value = try CallVideoWire.picture(packet(body, ticks: UInt64.max, flags: flags))
            test.check(value.ticks90k == UInt64.max && value.fresh == (flags & 1 != 0) && value.whole == (flags & 2 != 0), "all receive flags")
        }
        rejects(test, "unknown receive flags") { _ = try CallVideoWire.picture(packet(body, flags: 4)) }
        var reserved = packet(body)
        reserved[12] = 1
        rejects(test, "reserved receive bytes") { _ = try CallVideoWire.picture(reserved) }
        for count in 0...CallVideoWire.headerSize {
            rejects(test, "short or empty frame \(count)") { _ = try CallVideoWire.picture(Data(repeating: 0, count: count)) }
        }
        let largest = Data(repeating: 1, count: CallVideoWire.maximumPictureSize)
        test.check(try CallVideoWire.picture(packet(largest)).bytes.count == CallVideoWire.maximumPictureSize, "maximum frame")
        rejects(test, "oversized receive frame") { _ = try CallVideoWire.picture(packet(largest + Data([1]))) }
        // Data slices have nonzero indices; framing must not assume zero-based storage.
        let prefixed = Data([99, 98, 97]) + packet(body)
        test.check(try CallVideoWire.picture(prefixed.dropFirst(3)) == parsed, "unaligned sliced packet")
    }

    private static func h264(_ test: Checks) throws {
        let mixed = Data([0, 0, 0, 0, 1]) + sps + Data([0, 0, 1]) + pps + Data([0, 0, 0, 1]) + idr + Data([0, 0])
        test.check(try CallVideoWire.nalus(mixed) == [sps, pps, idr], "mixed start codes and Annex-B padding")
        let escaped = Data([0x65, 0, 0, 3, 1, 0x80])
        test.check(try CallVideoWire.nalus(Data([0, 0, 1]) + escaped) == [escaped], "emulation prevention bytes")
        let sei = Data([0x06, 0x80])
        for width in [1, 2, 4] {
            let source = [sei, idr, idr, delta]
            let avcc = try CallVideoWire.avcc(source, lengthSize: width)
            let annex = try CallVideoWire.annexB(avcc, lengthSize: width, parameterSets: [sps, pps])
            test.check(try CallVideoWire.nalus(annex) == [sps, pps] + source, "multi-slice AVCC width \(width)")
            let other = try CallVideoWire.annexB(CallVideoWire.avcc([delta], lengthSize: width), lengthSize: width, parameterSets: [sps, pps])
            test.check(try CallVideoWire.nalus(other) == [delta], "delta excludes configuration")
        }
        for body in [Data(), Data([0, 0, 1]), Data([1, 0, 0, 1, 0x65]), Data([0, 0, 1, 0x80]), Data([0, 0, 1, 0x60]),
                     Data([0, 0, 1, 0x78]), Data([0, 0, 1, 0x65, 0, 0, 1])] {
            rejects(test, "invalid Annex-B") { _ = try CallVideoWire.nalus(body) }
        }
        for body in [Data(), Data([0]), Data([0, 0, 0, 0]), Data([0, 0, 0, 8, 0x65]), Data([255, 255, 255, 255]),
                     Data([0, 0, 0, 1, 0x80]), Data([0, 0, 0, 1, 0x65, 0])] {
            rejects(test, "invalid AVCC") { _ = try CallVideoWire.annexB(body, lengthSize: 4) }
        }
        rejects(test, "invalid length prefix width") { _ = try CallVideoWire.avcc([idr], lengthSize: 3) }
        rejects(test, "empty NAL") { _ = try CallVideoWire.avcc([Data()]) }
        rejects(test, "one-byte NAL length overflow") { _ = try CallVideoWire.avcc([Data(repeating: 0x65, count: 256)], lengthSize: 1) }
        rejects(test, "too many NALs") { _ = try CallVideoWire.nalus(Data((0..<513).flatMap { _ in [UInt8(0), 0, 1, 0x65] })) }
        rejects(test, "AVCC total capacity") { _ = try CallVideoWire.avcc([Data(repeating: 0x65, count: CallVideoWire.maximumPictureSize)]) }
        var random = UInt64(0x9e3779b97f4a7c15)
        for count in 0..<4_000 {
            var bytes = [UInt8]()
            for _ in 0..<(count % 128) {
                random ^= random << 13; random ^= random >> 7; random ^= random << 17
                bytes.append(UInt8(truncatingIfNeeded: random))
            }
            let data = Data(bytes)
            if let units = try? CallVideoWire.nalus(data) {
                test.check(!units.isEmpty && units.allSatisfy { !$0.isEmpty }, "fuzz parsed NALs")
            }
            _ = try? CallVideoWire.annexB(data, lengthSize: [1, 2, 4][count % 3])
            _ = try? CallVideoWire.picture(data)
        }
        test.check(true, "4,000 malformed-packet fuzz cases survived")
    }

    private static func policy(_ test: Checks) {
        var policy = CallVideoRatePolicy()
        test.check(policy.rate == 600_000 && policy.tier == 1, "initial rate")
        policy.update(0)
        test.check(policy.rate == 600_000 && policy.size(portrait: true).width == 544 && policy.size(portrait: true).height == 960, "unknown estimate")
        policy.update(UInt32.max)
        test.check(policy.rate == 2_500_000 && policy.tier == 2, "rate upper clamp without overflow")
        test.check(policy.size(portrait: false).width == 1280 && policy.size(portrait: false).height == 720, "landscape tier")
        policy.update(1)
        test.check(policy.rate == 100_000 && policy.tier == 0, "rate lower clamp")
        policy.update(624_999)
        test.check(policy.tier == 0, "upgrade needs headroom")
        policy.update(625_000)
        test.check(policy.rate == 500_000 && policy.tier == 1, "25 percent upgrade headroom")
        policy.update(650_000)
        test.check(policy.rate == 500_000, "rate ignores small changes")
        policy.update(1_718_750)
        test.check(policy.tier == 2 && policy.rate == 1_375_000, "largest size upgrade")
        policy.update(1_375_000)
        test.check(policy.tier == 2 && policy.rate == 1_100_000, "larger tier retained down to threshold")
        policy.update(1_374_999)
        test.check(policy.tier == 1, "size downgrade")
        var clock = CallVideoClock()
        test.check(clock.ticks(nanoseconds: 9_000_000_000) == 1, "clock begins")
        test.check(clock.ticks(nanoseconds: 10_000_000_000) == 90_000, "90 kHz clock")
        test.check(clock.ticks(nanoseconds: 10_000_000_000) == 90_001, "equal capture times")
        test.check(clock.ticks(nanoseconds: 8_000_000_000) == 90_002, "backward capture time")
        test.check(clock.ticks(nanoseconds: 19_000_000_000) == 900_000, "camera restart keeps clock")
        test.check(clock.ticks(nanoseconds: UInt64.max) > 900_000, "clock multiplication does not overflow")
    }

    private static func continuity(_ test: Checks) {
        var gate = CallVideoContinuity()
        let delta = CallVideoWire.Picture(ticks90k: 1, fresh: false, whole: true, bytes: Self.delta)
        let key = CallVideoWire.Picture(ticks90k: 2, fresh: true, whole: false, bytes: idr)
        test.check(!gate.accepts(delta, idr: false), "startup waits for IDR")
        test.check(gate.shouldRequest(at: 0) && !gate.shouldRequest(at: 499) && gate.shouldRequest(at: 500), "refresh throttle")
        test.check(!gate.accepts(key, idr: false), "fresh metadata alone is insufficient")
        test.check(gate.accepts(key, idr: true), "fresh IDR recovers despite prior gap")
        test.check(gate.accepts(delta, idr: false) && !gate.shouldRequest(at: 1_000), "contiguous inter frame")
        let lost = CallVideoWire.Picture(ticks90k: 3, fresh: false, whole: false, bytes: Self.delta)
        test.check(!gate.accepts(lost, idr: false) && !gate.accepts(delta, idr: false), "loss gates later inter frames")
        test.check(gate.accepts(key, idr: true), "keyframe resumes")
        gate.lost()
        test.check(gate.waiting && !gate.accepts(delta, idr: false), "decoder failure waits too")
    }

    private static func transport(_ test: Checks) {
        let log = CallVideoTestLog()
        var bridge = CallVideoBridge(show: { handle, bytes, ticks in log.append("show:\(handle):\(bytes.count):\(ticks)") },
            rate: { handle in log.append("rate:\(handle)"); return 700_000 },
            wantsRefresh: { handle in log.append("wants:\(handle)"); return true },
            seen: { handle, into, capacity, wait in
                log.append("seen:\(handle):\(capacity):\(wait)")
                into[0] = 42
                return capacity + 100
            }, refresh: { handle in log.append("refresh:\(handle)") })
        let transport = CallVideoTransport(handle: 77, bridge: bridge)
        transport.show(idr, ticks90k: 90_000)
        test.check(log.values.isEmpty, "camera initially off")
        transport.sendCamera(true)
        transport.show(idr, ticks90k: 90_000)
        test.check(log.values == ["show:77:4:90000"], "outgoing data and ticks unchanged")
        test.check(transport.rate() == 700_000 && transport.wantsRefresh(), "feedback")
        var buffer = [UInt8](repeating: 0, count: 100)
        test.check(transport.seen(into: &buffer) == 200 && buffer[0] == 42, "oversize sentinel preserved")
        test.check(log.values.contains("seen:77:100:50"), "bounded receive wait")
        transport.refresh()
        transport.sendCamera(false)
        let beforeOff = log.values.count
        transport.show(idr, ticks90k: 99)
        test.check(log.values.count == beforeOff, "off gates output immediately")
        transport.close()
        let beforeClose = log.values.count
        transport.sendCamera(true)
        transport.show(idr, ticks90k: 99)
        test.check(transport.rate() == 0 && !transport.wantsRefresh() && transport.seen(into: &buffer) == 0, "closed neutral values")
        transport.refresh()
        transport.close()
        test.check(!transport.isOpen && log.values.count == beforeClose, "no C calls after close; repeat close safe")

        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let readDone = DispatchSemaphore(value: 0)
        let closeStarted = DispatchSemaphore(value: 0)
        let closed = DispatchSemaphore(value: 0)
        let feedback = DispatchSemaphore(value: 0)
        bridge.seen = { _, _, _, _ in entered.signal(); _ = release.wait(timeout: .now() + 3); return 0 }
        let busy = CallVideoTransport(handle: 78, bridge: bridge)
        DispatchQueue.global().async {
            var bytes = [UInt8](repeating: 0, count: 1)
            _ = busy.seen(into: &bytes)
            readDone.signal()
        }
        test.check(entered.wait(timeout: .now() + 1) == .success, "reader entered")
        DispatchQueue.global().async { _ = busy.rate(); feedback.signal() }
        test.check(feedback.wait(timeout: .now() + 1) == .success, "blocking receive does not lock outgoing feedback")
        DispatchQueue.global().async { closeStarted.signal(); busy.close(); closed.signal() }
        test.check(closeStarted.wait(timeout: .now() + 1) == .success, "close started")
        test.check(closed.wait(timeout: .now() + .milliseconds(30)) == .timedOut, "close waits for in-flight C call")
        release.signal()
        test.check(readDone.wait(timeout: .now() + 1) == .success && closed.wait(timeout: .now() + 1) == .success, "close finishes after native reader")
        test.check(!busy.isOpen && busy.rate() == 0, "closed handle stays closed")
        let invalid = CallVideoTransport(handle: 0, bridge: bridge)
        test.check(!invalid.isOpen && invalid.rate() == 0, "zero handle is inert")
    }

    private static func synthetic(_ test: Checks) throws {
        guard CommandLine.arguments.count > 1 else { return }
        let bytes = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
        let units = try CallVideoWire.nalus(bytes)
        test.check(units.contains { $0.first.map { $0 & 31 == 7 } ?? false }, "synthetic SPS")
        test.check(units.contains { $0.first.map { $0 & 31 == 8 } ?? false }, "synthetic PPS")
        test.check(units.contains { $0.first.map { $0 & 31 == 5 } ?? false }, "synthetic IDR")
        test.check(units.contains { $0.first.map { $0 & 31 == 1 } ?? false }, "synthetic inter frames")
        let avcc = try CallVideoWire.avcc(units)
        let normalized = try CallVideoWire.annexB(avcc, lengthSize: 4)
        test.check(try CallVideoWire.nalus(normalized) == units, "real H264 multi-frame round trip")
        if CommandLine.arguments.count > 2 { try normalized.write(to: URL(fileURLWithPath: CommandLine.arguments[2])) }
    }
}

private final class Checks {
    private(set) var count = 0
    func check(_ value: Bool, _ title: String) {
        count += 1
        if !value { fatalError("FAILED: \(title)") }
    }
}

private final class CallVideoTestLog: @unchecked Sendable {
    private let lock = NSLock()
    private var rows: [String] = []
    var values: [String] { lock.lock(); defer { lock.unlock() }; return rows }
    func append(_ value: String) { lock.lock(); rows.append(value); lock.unlock() }
}
