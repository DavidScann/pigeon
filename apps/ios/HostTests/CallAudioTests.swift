import Foundation

/// Synthetic checks for the production handoff used by the iOS audio graph.
@main struct CallAudioTests {
    private static var checks = 0
    private struct Failed: Error, CustomStringConvertible { let description: String }
    private final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0
        var value: Int { lock.lock(); defer { lock.unlock() }; return count }
        func increment() { lock.lock(); defer { lock.unlock() }; count += 1 }
    }

    private static func expect(_ value: @autoclosure () -> Bool, _ description: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failed(description: "Line \(line): \(description)") }
    }

    static func main() throws {
        try levels()
        try underrunAndWrap()
        try sustainedPlayback()
        try microphoneBackpressure()
        try stoppedWork()
        try concurrentLeases()
        print("Call audio: \(checks) synthetic checks passed")
    }

    private static func write(_ input: [Int16], to ring: CallAudioRing) -> Int { input.withUnsafeBufferPointer { ring.write($0) } }

    private static func render(_ ring: CallAudioRing, _ count: Int) -> (samples: [Float], count: Int) {
        // A nonzero sentinel detects incomplete zero-filling on underrun/close.
        var output = Array(repeating: Float(7), count: count)
        let taken = output.withUnsafeMutableBufferPointer { ring.render(into: $0) }
        return (output, taken)
    }

    private static func levels() throws {
        try expect(CallAudioPCM.rate == 48_000 && CallAudioPCM.turn == 480, "10 ms bridge turns use 48 kHz mono")
        try expect(CallAudioPCM.float(.min) == -1, "the negative signed PCM endpoint maps to -1")
        try expect(CallAudioPCM.float(.max) < 1, "positive PCM does not overflow or clip above 1")
        try expect(CallAudioPCM.float(0) == 0, "silence has no DC offset")
        try expect(CallAudioPCM.float(-16_384) == -0.5 && CallAudioPCM.float(16_384) == 0.5, "signed samples retain their level")
    }

    private static func underrunAndWrap() throws {
        let ring = CallAudioRing(capacity: 5)
        let empty = render(ring, 7)
        try expect(empty.count == 0 && empty.samples == Array(repeating: 0, count: 7), "startup underrun initializes every output frame")
        try expect(write([1, 2, 3, 4], to: ring) == 4, "initial samples fit")
        try expect(render(ring, 3).samples == [1, 2, 3].map { CallAudioPCM.float(Int16($0)) }, "PCM frames are consumed in order")
        try expect(write([5, 6, 7, 8, 9], to: ring) == 4 && ring.buffered == 5, "full ring refuses excess audio without growing delay")
        let wrapped = render(ring, 8)
        try expect(wrapped.count == 5 && wrapped.samples == [4, 5, 6, 7, 8, 0, 0, 0].map { CallAudioPCM.float(Int16($0)) }, "wrapped frames precede the silent underrun tail")
        try expect(ring.buffered == 0, "underrun leaves no replayable stale samples")
        try expect(write([.min, .max], to: ring) == 2, "endpoint samples fit")
        let endpoints = render(ring, 2)
        try expect(endpoints.samples == [-1, Float(Int16.max) / 32_768], "both signed endpoints survive the render path")
        try expect(write([11, 12], to: ring) == 2, "samples can arrive before teardown")
        ring.close()
        ring.close()
        try expect(write([13], to: ring) == 0 && ring.buffered == 0, "close is idempotent and refuses late bridge results")
        let closed = render(ring, 6)
        try expect(closed.count == 0 && closed.samples.allSatisfy { $0 == 0 }, "an old graph always renders silence after close")
    }

    private static func sustainedPlayback() throws {
        let ring = CallAudioRing(capacity: 97)
        var expected: [Int16] = []
        var seed: UInt64 = 0x1A2B3C4D
        func next(_ upper: Int) -> Int {
            seed = seed &* 6_364_136_223_846_793_005 &+ 1
            return Int(seed >> 32) % upper
        }
        // Different packet/callback lengths model 44.1 kHz/HFP mixer demand.
        // This checks the bounded handoff, not AVAudioConverter itself.
        for _ in 0..<4_000 {
            if next(2) == 0 {
                let input = (0..<next(151)).map { _ in Int16(truncatingIfNeeded: next(65_536)) }
                let accepted = write(input, to: ring)
                let wanted = min(input.count, 97 - expected.count)
                try expect(accepted == wanted, "variable producer chunks obey the fixed playback bound")
                expected.append(contentsOf: input.prefix(accepted))
            } else {
                let count = next(173)
                let output = render(ring, count)
                let taken = min(count, expected.count)
                let wanted = expected.prefix(taken).map(CallAudioPCM.float) + Array(repeating: Float(0), count: count - taken)
                try expect(output.count == taken && output.samples == wanted, "arbitrary callback sizes preserve the continuous PCM stream")
                expected.removeFirst(taken)
            }
            try expect(ring.buffered == expected.count, "reported occupancy agrees with consumed frames")
        }
    }

    private static func microphoneBackpressure() throws {
        let pool = CallAudioBufferPool(["one", "two"])
        guard let first = pool.take(), let second = pool.take() else { throw Failed(description: "initial buffers unavailable") }
        try expect(first.index != second.index && first.buffer != second.buffer, "a microphone block owns an exclusive buffer")
        try expect(pool.take() == nil, "a busy worker drops input without allocating more buffers")
        pool.putBack(first.index)
        pool.putBack(first.index)
        pool.putBack(-1)
        pool.putBack(999)
        guard let reused = pool.take() else { throw Failed(description: "returned buffer was not reusable") }
        try expect(reused.index == first.index && pool.take() == nil, "duplicate or invalid returns cannot lease a buffer twice")
        pool.close()
        pool.putBack(second.index)
        pool.putBack(reused.index)
        pool.close()
        try expect(!pool.isOpen && pool.take() == nil, "closing while buffers are leased cannot revive a stopped microphone")
    }

    private static func stoppedWork() throws {
        let pool = CallAudioBufferPool([0, 1, 2])
        let queue = DispatchQueue(label: "call-audio-test-stop")
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let sent = Counter()
        guard let first = pool.take(), let second = pool.take() else { throw Failed(description: "no microphone slots") }
        queue.async {
            // Represents a bridge call already admitted before close.
            entered.signal()
            release.wait()
            sent.increment()
            pool.putBack(first.index)
        }
        guard entered.wait(timeout: .now() + 3) == .success else { throw Failed(description: "worker did not begin") }
        queue.async {
            defer { pool.putBack(second.index) }
            if pool.isOpen { sent.increment() }
        }
        pool.close()
        release.signal()
        queue.sync {}
        try expect(sent.value == 1, "stop drains the in-flight call while queued capture cannot call the bridge")
        try expect(pool.take() == nil, "a tap racing after the drain cannot obtain another slot")
    }

    private static func concurrentLeases() throws {
        let pool = CallAudioBufferPool(Array(0..<4))
        let lock = NSLock()
        var leased = Set<Int>()
        var duplicate = false
        DispatchQueue.concurrentPerform(iterations: 8) { _ in
            for _ in 0..<2_000 {
                guard let slot = pool.take() else { continue }
                lock.lock()
                if !leased.insert(slot.index).inserted { duplicate = true }
                lock.unlock()
                lock.lock()
                leased.remove(slot.index)
                lock.unlock()
                pool.putBack(slot.index)
            }
        }
        try expect(!duplicate && leased.isEmpty, "concurrent microphone callbacks never share leased storage")
        var returned = Set<Int>()
        while let slot = pool.take() { returned.insert(slot.index) }
        try expect(returned == Set(0..<4), "bounded capture capacity is restored after concurrent use")
    }
}
