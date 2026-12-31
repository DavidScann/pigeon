#if os(iOS)
import AVFoundation

/// One native call's microphone and speaker. Stop before releasing the Rust handle.
/// Both directions use the same Voice Processing I/O unit, so playback is the
/// acoustic echo reference; the microphone must never be connected to the mixer.
@MainActor final class CallAudio {
    enum Failure: LocalizedError {
        case invalidHandle, microphoneDenied, unavailable, conversion, interrupted

        var errorDescription: String? {
            switch self {
            case .invalidHandle: return "This call is no longer available."
            case .microphoneDenied: return "Turn on the microphone for Pigeon in Settings to make calls."
            case .unavailable: return "This iPhone’s microphone or speaker is unavailable."
            case .conversion: return "The call’s audio format is unavailable."
            case .interrupted: return "Call audio was interrupted and could not resume."
            }
        }
    }

    /// Initial failures are thrown from start; subsequent failures also post this
    /// notification on the main actor, with error and handle in userInfo.
    static let failedNotification = Notification.Name("PigeonCallAudioFailed")
    private(set) var lastError: Error?

    private let session = AVAudioSession.sharedInstance()
    private var previousSession: CallAudioSessionState?
    private var handle: UInt64?
    private var generation: UInt64 = 0
    private var graphGeneration: UInt64 = 0
    private var aloud = false
    private var interrupted = false
    private var servicesLost = false
    private var graph: CallAudioGraph?
    private var route = ""
    private var observers: [NSObjectProtocol] = []
    private var engineObserver: NSObjectProtocol?
    private var restart: Task<Void, Never>?

    init() {}

    func start(handle: UInt64) async throws {
        try Task.checkCancellation()
        if self.handle == handle, graph?.isRunning == true { return }
        stop()
        lastError = nil
        guard handle != 0 else { throw Failure.invalidHandle }
        self.handle = handle
        let ticket = generation
        do {
            let granted = await permission()
            try Task.checkCancellation()
            // Permission may finish after stop(), or after a different call starts.
            guard generation == ticket else { throw CancellationError() }
            guard granted else { throw Failure.microphoneDenied }
            previousSession = CallAudioSessionState(session)
            observe(ticket)
            try build(ticket)
            try Task.checkCancellation()
        } catch {
            if generation == ticket {
                stop()
                if !(error is CancellationError) { lastError = error }
            }
            throw error
        }
    }

    /// Returns only after in-flight PCM bridge calls have finished. Queued or late
    /// microphone callbacks cannot use the handle once this returns.
    func stop() {
        generation &+= 1
        restart?.cancel()
        restart = nil
        for observer in observers { NotificationCenter.default.removeObserver(observer) }
        observers.removeAll()
        stopGraph()
        handle = nil
        interrupted = false
        servicesLost = false
        previousSession?.restore(session)
        previousSession = nil
    }

    /// Headsets keep priority. This chooses the phone's default when no headset
    /// is connected, including when a headset is unplugged later in the call.
    func speaker(_ on: Bool) {
        aloud = on
        guard handle != nil, previousSession != nil, !interrupted, !servicesLost else { return }
        do { try setSpeaker() } catch { fail(error) }
    }

    private func permission() async -> Bool {
        switch session.recordPermission {
        case .granted: return true
        case .denied: return false
        case .undetermined:
            return await withCheckedContinuation { next in
                session.requestRecordPermission { next.resume(returning: $0) }
            }
        @unknown default: return false
        }
    }

    private func build(_ ticket: UInt64) throws {
        guard generation == ticket, let handle, !interrupted, !servicesLost else { throw CancellationError() }
        // allowBluetooth is the HFP option available since before iOS 16. A2DP
        // would add substantial delay and cannot supply the headset microphone.
        try session.setCategory(.playAndRecord, mode: .voiceChat, options: [.allowBluetooth])
        // These are preferences. Bluetooth and USB routes may choose other rates;
        // the capture converter and the output mixer handle their actual formats.
        try? session.setPreferredSampleRate(CallAudioPCM.rate)
        try? session.setPreferredIOBufferDuration(0.01)
        try session.setActive(true)
        try setSpeaker()
        let graphTicket = graphGeneration
        let next = try CallAudioGraph(handle: handle, duration: session.ioBufferDuration) { [weak self] error in
            Task { @MainActor [weak self] in
                guard let self, self.generation == ticket, self.graphGeneration == graphTicket else { return }
                self.fail(error)
            }
        }
        graph = next
        route = routeSignature()
        engineObserver = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: next.engine, queue: .main) { [weak self, weak next] _ in
            Task { @MainActor [weak self, weak next] in
                guard let self, let next, self.generation == ticket, self.graph === next else { return }
                self.rebuild(ticket)
            }
        }
    }

    private func setSpeaker() throws {
        let outputs = session.currentRoute.outputs
        let external = outputs.contains { $0.portType != .builtInReceiver && $0.portType != .builtInSpeaker }
        guard !external else { return }
        let usingSpeaker = outputs.contains { $0.portType == .builtInSpeaker }
        if aloud != usingSpeaker { try session.overrideOutputAudioPort(aloud ? .speaker : .none) }
    }

    private func routeSignature() -> String {
        let ports = session.currentRoute.inputs + session.currentRoute.outputs
        return ports.map { $0.uid + ":" + $0.portType.rawValue }.joined(separator: "|") + ":\(session.sampleRate)"
    }

    private func observe(_ ticket: UInt64) {
        let center = NotificationCenter.default
        for name in [AVAudioSession.routeChangeNotification, AVAudioSession.interruptionNotification,
                     AVAudioSession.mediaServicesWereLostNotification, AVAudioSession.mediaServicesWereResetNotification] {
            observers.append(center.addObserver(forName: name, object: session, queue: .main) { [weak self] note in
                Task { @MainActor [weak self] in
                    guard let self, self.generation == ticket, self.handle != nil else { return }
                    self.changed(note, ticket: ticket)
                }
            })
        }
    }

    private func changed(_ note: Notification, ticket: UInt64) {
        switch note.name {
        case AVAudioSession.interruptionNotification:
            guard let value = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue,
                  let type = AVAudioSession.InterruptionType(rawValue: value) else { return }
            if type == .began {
                interrupted = true
                restart?.cancel()
                restart = nil
                stopGraph()
            } else {
                let raw = (note.userInfo?[AVAudioSessionInterruptionOptionKey] as? NSNumber)?.uintValue ?? 0
                guard AVAudioSession.InterruptionOptions(rawValue: raw).contains(.shouldResume) else {
                    fail(Failure.interrupted)
                    return
                }
                interrupted = false
                rebuild(ticket)
            }
        case AVAudioSession.mediaServicesWereLostNotification:
            servicesLost = true
            restart?.cancel()
            restart = nil
            stopGraph()
        case AVAudioSession.mediaServicesWereResetNotification:
            servicesLost = false
            rebuild(ticket)
        case AVAudioSession.routeChangeNotification:
            let raw = (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? NSNumber)?.uintValue ?? 0
            let reason = AVAudioSession.RouteChangeReason(rawValue: raw)
            if reason == .categoryChange, session.category == .playAndRecord, session.mode == .voiceChat { return }
            // Our own speaker override already has this route. Avoid a feedback
            // loop from the notifications sent by configuring the next graph.
            if reason == .override, graph != nil, route == routeSignature() { return }
            if reason == .newDeviceAvailable || reason == .oldDeviceUnavailable {
                try? session.overrideOutputAudioPort(.none)
            }
            rebuild(ticket)
        default: break
        }
    }

    private func rebuild(_ ticket: UInt64, attempt: Int = 0) {
        guard generation == ticket, handle != nil, !interrupted, !servicesLost else { return }
        restart?.cancel()
        stopGraph()
        // Route formats often settle just after their notification. No graph or
        // microphone work remains active while we wait. Retries stay bounded.
        restart = Task { [weak self] in
            do { try await Task.sleep(nanoseconds: attempt == 0 ? 80_000_000 : 200_000_000) } catch { return }
            guard !Task.isCancelled else { return }
            self?.resume(ticket, attempt: attempt)
        }
    }

    private func resume(_ ticket: UInt64, attempt: Int) {
        guard generation == ticket, handle != nil, !interrupted, !servicesLost else { return }
        restart = nil
        do { try build(ticket) } catch {
            if attempt < 2 { rebuild(ticket, attempt: attempt + 1) } else { fail(error) }
        }
    }

    private func stopGraph() {
        graphGeneration &+= 1
        if let engineObserver { NotificationCenter.default.removeObserver(engineObserver) }
        engineObserver = nil
        graph?.stop()
        graph = nil
        route = ""
    }

    private func fail(_ error: Error) {
        guard let handle else { return }
        stop()
        lastError = error
        NotificationCenter.default.post(name: Self.failedNotification, object: self, userInfo: ["error": error, "handle": handle])
    }

    deinit {
        restart?.cancel()
        for observer in observers { NotificationCenter.default.removeObserver(observer) }
        if let engineObserver { NotificationCenter.default.removeObserver(engineObserver) }
        graph?.stop()
        previousSession?.restore(session)
    }
}

private struct CallAudioSessionState {
    let category: AVAudioSession.Category
    let mode: AVAudioSession.Mode
    let options: AVAudioSession.CategoryOptions
    let rate: Double
    let duration: TimeInterval

    init(_ session: AVAudioSession) {
        category = session.category
        mode = session.mode
        options = session.categoryOptions
        rate = session.preferredSampleRate
        duration = session.preferredIOBufferDuration
    }

    func restore(_ session: AVAudioSession) {
        try? session.overrideOutputAudioPort(.none)
        try? session.setActive(false, options: .notifyOthersOnDeactivation)
        try? session.setCategory(category, mode: mode, options: options)
        if rate > 0 { try? session.setPreferredSampleRate(rate) }
        if duration > 0 { try? session.setPreferredIOBufferDuration(duration) }
    }
}

private final class CallAudioGraph {
    let engine: AVAudioEngine
    private let input: AVAudioInputNode
    private let pump: CallAudioPump
    private var stopped = false
    private var tapped = false

    var isRunning: Bool { engine.isRunning }

    init(handle: UInt64, duration: TimeInterval, failed: @escaping (Error) -> Void) throws {
        let engine = AVAudioEngine()
        let input = engine.inputNode
        // Enabling either I/O node enables voice processing on both directions.
        // A plain measurement/default session would not provide acoustic AEC.
        try input.setVoiceProcessingEnabled(true)
        input.isVoiceProcessingBypassed = false
        input.isVoiceProcessingAGCEnabled = true
        let format = input.outputFormat(forBus: 0)
        let output = engine.outputNode.inputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0, output.sampleRate > 0, output.channelCount > 0,
              let voice = AVAudioFormat(standardFormatWithSampleRate: CallAudioPCM.rate, channels: 1) else { throw CallAudio.Failure.unavailable }
        let pump = try CallAudioPump(handle: handle, input: format, duration: duration, failed: failed)
        self.engine = engine
        self.input = input
        self.pump = pump
        let ring = pump.played
        let source = AVAudioSourceNode(format: voice) { silence, _, frames, audio in
            let buffers = UnsafeMutableAudioBufferListPointer(audio)
            guard buffers.count == 1, let bytes = buffers[0].mData,
                  Int(buffers[0].mDataByteSize) >= Int(frames) * MemoryLayout<Float>.size else {
                for buffer in buffers {
                    buffer.mData?.initializeMemory(as: UInt8.self, repeating: 0, count: Int(buffer.mDataByteSize))
                }
                silence.pointee = true
                return noErr
            }
            let out = UnsafeMutableBufferPointer(start: bytes.assumingMemoryBound(to: Float.self), count: Int(frames))
            silence.pointee = ObjCBool(ring.render(into: out) == 0)
            return noErr
        }
        engine.attach(source)
        // The mixer performs 48 kHz -> route-rate conversion, including HFP.
        engine.connect(source, to: engine.mainMixerNode, format: voice)
        engine.connect(engine.mainMixerNode, to: engine.outputNode, format: output)
        input.installTap(onBus: 0, bufferSize: 1_024, format: format) { buffer, _ in pump.capture(buffer) }
        tapped = true
        do {
            pump.start()
            engine.prepare()
            try engine.start()
        } catch { stop(); throw error }
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        pump.close()
        if tapped { input.removeTap(onBus: 0); tapped = false }
        engine.stop()
        pump.drain()
        engine.reset()
    }

    deinit { stop() }
}

/// All converter and C bridge work runs on this queue, never on the render thread.
private final class CallAudioPump: @unchecked Sendable {
    let played: CallAudioRing
    private let queue = DispatchQueue(label: "pigeon.call.audio", qos: .userInteractive)
    private let handle: UInt64
    private let pool: CallAudioBufferPool<AVAudioPCMBuffer>
    private let converter: AVAudioConverter
    private let feed: AVAudioPCMBuffer
    private let converted: AVAudioPCMBuffer
    private let target: Int
    private let failed: (Error) -> Void
    private var timer: DispatchSourceTimer?
    private var samples = Array(repeating: Int16(0), count: CallAudioPCM.turn)
    private var reported = false

    init(handle: UInt64, input: AVAudioFormat, duration: TimeInterval, failed: @escaping (Error) -> Void) throws {
        self.handle = handle
        self.failed = failed
        target = min(9_600, max(1_440, Int(ceil(duration * CallAudioPCM.rate)) * 2))
        played = CallAudioRing(capacity: max(16_384, target * 2))
        let capacity = AVAudioFrameCount(max(8_192, ceil(input.sampleRate * 0.2)))
        guard let pcm = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: CallAudioPCM.rate, channels: 1, interleaved: true),
              let converter = AVAudioConverter(from: input, to: pcm),
              let feed = AVAudioPCMBuffer(pcmFormat: input, frameCapacity: capacity),
              let converted = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: 1_024) else { throw CallAudio.Failure.conversion }
        var buffers: [AVAudioPCMBuffer] = []
        for _ in 0..<4 {
            guard let buffer = AVAudioPCMBuffer(pcmFormat: input, frameCapacity: capacity) else { throw CallAudio.Failure.conversion }
            buffers.append(buffer)
        }
        pool = CallAudioBufferPool(buffers)
        self.converter = converter
        self.feed = feed
        self.converted = converted
        converter.downmix = input.channelCount > 1
        converter.sampleRateConverterQuality = AVAudioQuality.high.rawValue
    }

    func start() {
        queue.sync {
            play()
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now(), repeating: .milliseconds(10), leeway: .milliseconds(1))
            timer.setEventHandler { [weak self] in self?.play() }
            self.timer = timer
            timer.resume()
        }
    }

    func capture(_ buffer: AVAudioPCMBuffer) {
        guard let slot = pool.take() else { return }
        guard Self.copy(buffer, offset: 0, count: Int(buffer.frameLength), to: slot.buffer) else {
            pool.putBack(slot.index)
            return
        }
        queue.async {
            defer { Self.wipe(slot.buffer); self.pool.putBack(slot.index) }
            guard self.pool.isOpen else { return }
            self.send(slot.buffer)
        }
    }

    private func send(_ buffer: AVAudioPCMBuffer) {
        var offset = 0
        // The converter can request several small slices, or retain a partial
        // slice. It is never handed the same captured samples twice.
        while pool.isOpen {
            converted.frameLength = 0
            let previousOffset = offset
            var error: NSError?
            let status = converter.convert(to: converted, error: &error) { [feed] requested, state in
                let count = min(Int(requested), Int(buffer.frameLength) - offset)
                guard count > 0 else { state.pointee = .noDataNow; return nil }
                guard Self.copy(buffer, offset: offset, count: count, to: feed) else { state.pointee = .noDataNow; return nil }
                offset += count
                state.pointee = .haveData
                return feed
            }
            if let error { report(error); return }
            if status == .error { report(CallAudio.Failure.conversion); return }
            let count = Int(converted.frameLength)
            if count > 0, pool.isOpen, let samples = converted.int16ChannelData?[0] {
                pigeon_call_said(handle, samples, count)
            }
            if status == .inputRanDry || status == .endOfStream || (count == 0 && offset == previousOffset) { return }
        }
    }

    private func play() {
        guard pool.isOpen else { return }
        var missing = target - played.buffered
        while missing > 0, pool.isOpen {
            let count = min(missing, samples.count)
            samples.withUnsafeMutableBufferPointer { samples in
                for index in 0..<count { samples[index] = 0 }
                pigeon_call_play(handle, samples.baseAddress!, count)
                played.write(UnsafeBufferPointer(start: samples.baseAddress, count: count))
            }
            missing -= count
        }
    }

    private func report(_ error: Error) {
        guard !reported, pool.isOpen else { return }
        reported = true
        close()
        failed(error)
    }

    func close() { pool.close(); played.close() }

    func drain() {
        queue.sync {
            timer?.setEventHandler {}
            timer?.cancel()
            timer = nil
            converter.reset()
            Self.wipe(feed)
            Self.wipe(converted)
            for index in samples.indices { samples[index] = 0 }
        }
    }

    private static func copy(_ source: AVAudioPCMBuffer, offset: Int, count: Int, to destination: AVAudioPCMBuffer) -> Bool {
        guard source.format == destination.format, offset >= 0, count > 0,
              offset + count <= Int(source.frameLength), count <= Int(destination.frameCapacity) else { return false }
        let from = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: source.audioBufferList))
        let to = UnsafeMutableAudioBufferListPointer(destination.mutableAudioBufferList)
        guard from.count == to.count else { return false }
        let stride = Int(source.format.streamDescription.pointee.mBytesPerFrame)
        guard stride > 0 else { return false }
        let bytes = count * stride
        for index in 0..<from.count {
            guard from[index].mData != nil, to[index].mData != nil,
                  offset * stride + bytes <= Int(from[index].mDataByteSize) else { return false }
        }
        destination.frameLength = AVAudioFrameCount(count)
        for index in 0..<from.count { memcpy(to[index].mData!, from[index].mData!.advanced(by: offset * stride), bytes) }
        return true
    }

    private static func wipe(_ buffer: AVAudioPCMBuffer) {
        for audio in UnsafeMutableAudioBufferListPointer(buffer.mutableAudioBufferList) {
            audio.mData?.initializeMemory(as: UInt8.self, repeating: 0, count: Int(audio.mDataByteSize))
        }
        buffer.frameLength = 0
    }
}
#endif
