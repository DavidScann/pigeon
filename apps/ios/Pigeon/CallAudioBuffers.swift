import Foundation

/// The call bridge always uses signed, native-endian, 48 kHz mono samples.
enum CallAudioPCM {
    static let rate = 48_000.0
    static let turn = 480

    static func float(_ sample: Int16) -> Float { Float(sample) / 32_768 }
}

/// A bounded handoff to the audio render thread. The reader never waits on a lock.
/// Rust and the converter run elsewhere; a late producer is heard as silence.
final class CallAudioRing: @unchecked Sendable {
    private let lock = NSLock()
    private var samples: [Int16]
    private var head = 0
    private var count = 0
    private var open = true

    init(capacity: Int) {
        precondition(capacity > 0)
        samples = Array(repeating: 0, count: capacity)
    }

    var buffered: Int {
        lock.lock()
        defer { lock.unlock() }
        return count
    }

    /// Refuses excess samples instead of growing the playback delay.
    @discardableResult func write(_ input: UnsafeBufferPointer<Int16>) -> Int {
        lock.lock()
        defer { lock.unlock() }
        guard open else { return 0 }
        let accepted = min(input.count, samples.count - count)
        for index in 0..<accepted { samples[(head + count + index) % samples.count] = input[index] }
        count += accepted
        return accepted
    }

    /// Fills the complete output, including its silent tail after an underrun.
    @discardableResult func render(into output: UnsafeMutableBufferPointer<Float>) -> Int {
        output.initialize(repeating: 0)
        guard lock.try() else { return 0 }
        defer { lock.unlock() }
        guard open else { return 0 }
        let taken = min(output.count, count)
        for index in 0..<taken {
            output[index] = CallAudioPCM.float(samples[head])
            samples[head] = 0
            head = (head + 1) % samples.count
        }
        count -= taken
        return taken
    }

    /// Closing is permanent: callbacks left over from a stopped graph stay silent.
    func close() {
        lock.lock()
        defer { lock.unlock() }
        open = false
        for index in samples.indices { samples[index] = 0 }
        count = 0
        head = 0
    }
}

/// Preallocated microphone buffers. The tap drops a block when all slots are busy,
/// or the worker is stopping, rather than allocating or building an unbounded queue.
final class CallAudioBufferPool<Element>: @unchecked Sendable {
    private let lock = NSLock()
    private let buffers: [Element]
    private var available: [Int]
    private var leased: [Bool]
    private var open = true

    init(_ buffers: [Element]) {
        precondition(!buffers.isEmpty)
        self.buffers = buffers
        available = Array(buffers.indices.reversed())
        leased = Array(repeating: false, count: buffers.count)
    }

    var isOpen: Bool {
        lock.lock()
        defer { lock.unlock() }
        return open
    }

    func take() -> (index: Int, buffer: Element)? {
        guard lock.try() else { return nil }
        defer { lock.unlock() }
        guard open, let index = available.popLast() else { return nil }
        leased[index] = true
        return (index, buffers[index])
    }

    func putBack(_ index: Int) {
        lock.lock()
        defer { lock.unlock() }
        guard buffers.indices.contains(index), leased[index] else { return }
        leased[index] = false
        if open { available.append(index) }
    }

    func close() {
        lock.lock()
        defer { lock.unlock() }
        open = false
        available.removeAll(keepingCapacity: true)
    }
}
