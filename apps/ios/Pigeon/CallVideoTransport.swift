import Foundation

/// The closures make the handle lifetime contract testable without a live account or call.
struct CallVideoBridge: @unchecked Sendable {
    var show: (UInt64, Data, UInt64) -> Void
    var rate: (UInt64) -> UInt32
    var wantsRefresh: (UInt64) -> Bool
    var seen: (UInt64, UnsafeMutablePointer<UInt8>, Int, UInt32) -> Int
    var refresh: (UInt64) -> Void
}

/// Closing prevents new C calls and waits only for calls already inside the bridge (seen
/// waits at most 50 ms). Camera and VideoToolbox teardown can then run off the main thread.
/// No lock is held across a C call: reading a picture must not stall outgoing video.
final class CallVideoTransport: @unchecked Sendable {
    private let condition = NSCondition()
    private var handle: UInt64
    private var users = 0
    private var sending = false
    private let bridge: CallVideoBridge

    init(handle: UInt64, bridge: CallVideoBridge) { self.handle = handle; self.bridge = bridge }

    var isOpen: Bool {
        condition.lock()
        defer { condition.unlock() }
        return handle != 0
    }

    func sendCamera(_ enabled: Bool) {
        condition.lock()
        sending = enabled
        condition.unlock()
    }

    func close() {
        condition.lock()
        handle = 0
        sending = false
        while users > 0 { condition.wait() }
        condition.unlock()
    }

    func show(_ bytes: Data, ticks90k: UInt64) {
        guard !bytes.isEmpty, bytes.count <= CallVideoWire.maximumPictureSize else { return }
        use(sendingOnly: true) { bridge.show($0, bytes, ticks90k) }
    }

    func rate() -> UInt32 { use { bridge.rate($0) } ?? 0 }
    func wantsRefresh() -> Bool { use { bridge.wantsRefresh($0) } ?? false }
    func refresh() { use { bridge.refresh($0) } }

    func seen(into bytes: inout [UInt8]) -> Int {
        use { handle in
            bytes.withUnsafeMutableBufferPointer { into in
                guard let base = into.baseAddress else { return 0 }
                return bridge.seen(handle, base, into.count, 50)
            }
        } ?? 0
    }

    @discardableResult private func use<T>(sendingOnly: Bool = false, _ body: (UInt64) -> T) -> T? {
        condition.lock()
        guard handle != 0, !sendingOnly || sending else { condition.unlock(); return nil }
        let current = handle
        users += 1
        condition.unlock()
        defer {
            condition.lock()
            users -= 1
            if users == 0 { condition.broadcast() }
            condition.unlock()
        }
        return body(current)
    }
}

// The host test flag typechecks this exact adapter against pigeon.h without an Apple SDK.
#if os(iOS) || CALL_VIDEO_BRIDGE_TYPECHECK
extension CallVideoBridge {
    static var native: CallVideoBridge {
        CallVideoBridge(show: { handle, bytes, ticks in
            bytes.withUnsafeBytes { bytes in
                guard let pointer = bytes.bindMemory(to: UInt8.self).baseAddress else { return }
                pigeon_call_show(handle, pointer, bytes.count, ticks)
            }
        }, rate: { pigeon_call_rate($0) }, wantsRefresh: { pigeon_call_wants_refresh($0) },
            seen: { pigeon_call_seen($0, $1, $2, $3) }, refresh: { pigeon_call_refresh($0) })
    }
}
#endif
