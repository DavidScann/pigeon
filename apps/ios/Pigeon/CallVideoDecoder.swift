#if os(iOS)
import AVFoundation
import VideoToolbox

/// One bounded reader for the direct stream. It consumes and discards pictures while
/// inactive, so returning to the foreground cannot replay an accumulated video backlog.
final class CallVideoReceiver: @unchecked Sendable {
    private let queue = DispatchQueue(label: "call-video.receive", qos: .userInitiated)
    private let lock = NSLock()
    private var active = true
    private var revision: UInt64 = 0
    private let transport: CallVideoTransport
    private let display: CallVideoMailbox

    init(transport: CallVideoTransport, display: CallVideoMailbox) { self.transport = transport; self.display = display }

    func start() { queue.async { self.read() } }

    func setActive(_ active: Bool) {
        lock.lock()
        self.active = active
        revision &+= 1
        lock.unlock()
    }

    private func state() -> (active: Bool, revision: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        return (active, revision)
    }

    private func read() {
        let decoder = CallVideoDecoder()
        defer { decoder.reset() }
        var buffer = [UInt8](repeating: 0, count: CallVideoWire.capacity)
        var continuity = CallVideoContinuity()
        var revision = UInt64.max
        var lastImage: UInt64?
        while transport.isOpen {
            autoreleasepool {
                let state = self.state()
                if state.revision != revision {
                    revision = state.revision
                    decoder.reset(keepingParameterSets: true)
                    continuity.lost()
                    lastImage = nil
                }
                let beforeRead = DispatchTime.now().uptimeNanoseconds
                let count = transport.seen(into: &buffer)
                if count == 0, DispatchTime.now().uptimeNanoseconds - beforeRead < 1_000_000 {
                    // An ended/invalid native handle can return immediately despite wait_ms.
                    Thread.sleep(forTimeInterval: 0.005)
                }
                guard transport.isOpen else { return }
                let after = self.state()
                guard state.active, after.active, after.revision == revision else { return }
                let now = DispatchTime.now().uptimeNanoseconds / 1_000_000
                if count > buffer.count || count < 0 {
                    decoder.reset(keepingParameterSets: true)
                    continuity.lost()
                } else if count > 0 {
                    do {
                        let picture = try CallVideoWire.picture(Data(buffer.prefix(count)))
                        let units = try CallVideoWire.nalus(picture.bytes)
                        let idr = units.contains { $0.first.map { $0 & 31 == 5 } ?? false }
                        let wasWaiting = continuity.waiting
                        if continuity.accepts(picture, idr: idr) {
                            // A fresh IDR also flushes any reference frames left by a loss.
                            if wasWaiting { decoder.reset(keepingParameterSets: true) }
                            if let frame = try decoder.decode(picture, units: units), transport.isOpen {
                                display.offer(frame)
                                lastImage = now
                            }
                        } else if !wasWaiting { decoder.reset(keepingParameterSets: true) }
                    } catch {
                        decoder.reset(keepingParameterSets: true)
                        continuity.lost()
                    }
                }
                if count != 0, continuity.shouldRequest(at: now) { transport.refresh() }
                // The signaling UI can hide video sooner when the peer turns its camera off.
                // Also release a stale image if no new picture has arrived for a while.
                if let last = lastImage, now >= last, now - last >= 3_000 {
                    display.offer(nil)
                    lastImage = nil
                    decoder.reset(keepingParameterSets: true)
                    continuity.lost()
                }
            }
        }
    }
}

/// Queue-confined, low-latency VideoToolbox H.264 decoder. Parameter set changes rebuild
/// the format/session, which handles Android's adaptive sizes and portrait/landscape flips.
private final class CallVideoDecoder {
    private var sps: Data?
    private var pps: Data?
    private var format: CMVideoFormatDescription?
    private var session: VTDecompressionSession?

    func reset(keepingParameterSets keep: Bool = false) {
        if let session {
            VTDecompressionSessionWaitForAsynchronousFrames(session)
            VTDecompressionSessionInvalidate(session)
        }
        session = nil
        format = nil
        if !keep { sps = nil; pps = nil }
    }

    func decode(_ picture: CallVideoWire.Picture, units: [Data]) throws -> CallVideoFrame? {
        var changed = false
        for unit in units {
            switch unit.first.map({ $0 & 31 }) {
            case 7: if unit != sps { sps = unit; changed = true }
            case 8: if unit != pps { pps = unit; changed = true }
            default: break
            }
        }
        if changed {
            // Parameter-only access units can precede their IDR. Never decode the
            // next picture with the old session after learning new parameter sets.
            reset(keepingParameterSets: true)
        }
        let slices = units.filter { $0.first.map { (1...5).contains($0 & 31) } ?? false }
        guard !slices.isEmpty else { return nil }
        let idr = slices.contains { $0.first.map { $0 & 31 == 5 } ?? false }
        guard picture.ticks90k <= UInt64(Int64.max), !changed || idr else { throw CallVideoFailure.codec }
        if changed || session == nil {
            guard idr, let sps, let pps else { throw CallVideoFailure.codec }
            try open(sps: sps, pps: pps)
        }
        guard let session, let format else { throw CallVideoFailure.codec }
        let bytes = try CallVideoWire.avcc(units.filter { unit in
            guard let kind = unit.first.map({ $0 & 31 }) else { return false }
            return kind != 7 && kind != 8 && kind != 9
        })
        var block: CMBlockBuffer?
        var status = CMBlockBufferCreateWithMemoryBlock(allocator: kCFAllocatorDefault, memoryBlock: nil, blockLength: bytes.count,
            blockAllocator: kCFAllocatorDefault, customBlockSource: nil, offsetToData: 0, dataLength: bytes.count, flags: 0, blockBufferOut: &block)
        guard status == noErr, let block else { throw CallVideoFailure.video(status) }
        status = bytes.withUnsafeBytes { from in
            CMBlockBufferReplaceDataBytes(with: from.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: bytes.count)
        }
        guard status == noErr else { throw CallVideoFailure.video(status) }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMTime(value: Int64(picture.ticks90k), timescale: 90_000),
                                        decodeTimeStamp: .invalid)
        var size = bytes.count
        var sample: CMSampleBuffer?
        status = CMSampleBufferCreateReady(allocator: kCFAllocatorDefault, dataBuffer: block, formatDescription: format, sampleCount: 1,
            sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &sample)
        guard status == noErr, let sample else { throw CallVideoFailure.video(status) }
        let result = CallVideoDecodeResult()
        var flags: VTDecodeInfoFlags = []
        status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: &flags) { status, _, pixels, _, _ in
            result.status = status
            result.pixels = pixels
        }
        // No asynchronous-decode flag is requested. Waiting also makes callback lifetime
        // explicit if a decoder nevertheless reports asynchronous work.
        let waited = VTDecompressionSessionWaitForAsynchronousFrames(session)
        guard status == noErr, waited == noErr, result.status == noErr else {
            throw CallVideoFailure.video(status != noErr ? status : waited != noErr ? waited : result.status)
        }
        return result.pixels.map { CallVideoFrame(pixels: $0) }
    }

    private func open(sps: Data, pps: Data) throws {
        if let session {
            VTDecompressionSessionWaitForAsynchronousFrames(session)
            VTDecompressionSessionInvalidate(session)
        }
        session = nil
        format = nil
        var description: CMFormatDescription?
        let status = sps.withUnsafeBytes { s in
            pps.withUnsafeBytes { p in
                let pointers = [s.bindMemory(to: UInt8.self).baseAddress!, p.bindMemory(to: UInt8.self).baseAddress!]
                let sizes = [sps.count, pps.count]
                return pointers.withUnsafeBufferPointer { pointer in
                    sizes.withUnsafeBufferPointer { size in
                        CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: kCFAllocatorDefault, parameterSetCount: 2,
                            parameterSetPointers: pointer.baseAddress!, parameterSetSizes: size.baseAddress!, nalUnitHeaderLength: 4,
                            formatDescriptionOut: &description)
                    }
                }
            }
        }
        guard status == noErr, let description else { throw CallVideoFailure.video(status) }
        let dimensions = CMVideoFormatDescriptionGetDimensions(description)
        // This is a phone video call; never ask the decoder to allocate arbitrary dimensions.
        guard dimensions.width > 0, dimensions.height > 0, dimensions.width <= 4_096, dimensions.height <= 4_096,
              Int64(dimensions.width) * Int64(dimensions.height) <= 4_096 * 2_304 else { throw CallVideoFailure.codec }
        let attributes: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferMetalCompatibilityKey as String: true, kCVPixelBufferIOSurfacePropertiesKey as String: [:]
        ]
        var made: VTDecompressionSession?
        let created = VTDecompressionSessionCreate(allocator: kCFAllocatorDefault, formatDescription: description, decoderSpecification: nil,
            imageBufferAttributes: attributes as CFDictionary, outputCallback: nil, decompressionSessionOut: &made)
        guard created == noErr, let made else { throw CallVideoFailure.video(created) }
        format = description
        session = made
        VTSessionSetProperty(made, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
    }
}

/// The decode call and its explicit wait own this box; no image outlives that wait except
/// the retained pixel buffer handed to the bounded display mailbox.
private final class CallVideoDecodeResult: @unchecked Sendable {
    var status: OSStatus = noErr
    var pixels: CVPixelBuffer?
}
#endif
