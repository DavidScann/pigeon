#if os(iOS)
import AVFoundation
import CoreImage
import VideoToolbox

/// Owns all camera and encoder state on `queue`. It never configures the call's audio session.
final class CallVideoCapture: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    private let queue = DispatchQueue(label: "call-video.camera", qos: .userInitiated, autoreleaseFrequency: .workItem)
    private let transport: CallVideoTransport
    private let preview: CallVideoMailbox
    private let state: @Sendable (UInt64, Bool, String?) -> Void
    private var stateRevision: UInt64 = 0
    private var session: AVCaptureSession?
    private var output: AVCaptureVideoDataOutput?
    private var input: AVCaptureDeviceInput?
    private var observations: [NSObjectProtocol] = []
    private var front = true
    private var orientation: AVCaptureVideoOrientation = .portrait
    private var encoder: VTCompressionSession?
    private let scaler = CIContext(options: [.cacheIntermediates: false])
    private let colorSpace = CGColorSpaceCreateDeviceRGB()
    private var policy = CallVideoRatePolicy()
    private var clock = CallVideoClock()
    private var encodedSize: (width: Int32, height: Int32)?
    private var generation: UInt64 = 0
    private var pending: Set<UInt64> = []
    private var nextPicture: UInt64 = 0
    private var frames = 0
    private var forceFresh = true
    private var interrupted = false

    init(transport: CallVideoTransport, preview: CallVideoMailbox, state: @escaping @Sendable (UInt64, Bool, String?) -> Void) {
        self.transport = transport
        self.preview = preview
        self.state = state
    }

    func camera(_ on: Bool, orientation: AVCaptureVideoOrientation) async throws {
        try await withCheckedThrowingContinuation { (next: CheckedContinuation<Void, Error>) in
            queue.async {
                do {
                    self.orientation = orientation
                    if on { try self.open() } else { self.shutCamera() }
                    next.resume()
                } catch { self.shutCamera(); next.resume(throwing: error) }
            }
        }
    }

    func rotate(_ orientation: AVCaptureVideoOrientation) {
        queue.async {
            guard self.orientation != orientation else { return }
            self.orientation = orientation
            self.setConnection()
            self.shutEncoder()
        }
    }

    func flip() {
        queue.async {
            self.front.toggle()
            guard self.session != nil, self.transport.isOpen else { return }
            self.shutCamera()
            do { try self.open() } catch { self.shutCamera(); self.report(false, error.localizedDescription) }
        }
    }

    func stop() { queue.async { self.shutCamera() } }

    private func open() throws {
        guard transport.isOpen else { throw CancellationError() }
        if let session {
            setConnection()
            if !session.isRunning { session.startRunning() }
            report(session.isRunning && !interrupted, nil)
            return
        }
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else { throw CallVideoFailure.permission }
        let position: AVCaptureDevice.Position = front ? .front : .back
        guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: position)
            ?? AVCaptureDevice.default(for: .video) else { throw CallVideoFailure.camera }
        front = device.position == .front
        let input = try AVCaptureDeviceInput(device: device)
        let output = AVCaptureVideoDataOutput()
        output.alwaysDiscardsLateVideoFrames = true
        output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange]
        let session = AVCaptureSession()
        session.automaticallyConfiguresApplicationAudioSession = false
        session.beginConfiguration()
        if session.canSetSessionPreset(.hd1280x720) { session.sessionPreset = .hd1280x720 }
        guard session.canAddInput(input), session.canAddOutput(output) else {
            session.commitConfiguration()
            throw CallVideoFailure.camera
        }
        session.addInput(input)
        session.addOutput(output)
        session.commitConfiguration()
        try device.lockForConfiguration()
        if device.activeFormat.videoSupportedFrameRateRanges.contains(where: { $0.minFrameRate <= 30 && $0.maxFrameRate >= 30 }) {
            device.activeVideoMinFrameDuration = CMTime(value: 1, timescale: 30)
            device.activeVideoMaxFrameDuration = CMTime(value: 1, timescale: 30)
        }
        if device.isFocusModeSupported(.continuousAutoFocus) { device.focusMode = .continuousAutoFocus }
        device.unlockForConfiguration()
        (self.session, self.input, self.output) = (session, input, output)
        setConnection()
        output.setSampleBufferDelegate(self, queue: queue)
        observe(session)
        session.startRunning()
        guard transport.isOpen else { shutCamera(); throw CancellationError() }
        guard session.isRunning else { shutCamera(); throw CallVideoFailure.camera }
        report(true, nil)
    }

    private func setConnection() {
        guard let connection = output?.connection(with: .video) else { return }
        // AVCaptureVideoDataOutput physically rotates its pixel buffers. Thus both the
        // encoder and preview receive upright pixels; no nonstandard RTP rotation tag is needed.
        if connection.isVideoOrientationSupported { connection.videoOrientation = orientation }
        if connection.isVideoMirroringSupported {
            connection.automaticallyAdjustsVideoMirroring = false
            connection.isVideoMirrored = false
        }
    }

    private func observe(_ session: AVCaptureSession) {
        let center = NotificationCenter.default
        observations.append(center.addObserver(forName: .AVCaptureSessionRuntimeError, object: session, queue: nil) { [weak self] _ in
            self?.queue.async { [weak self] in
                guard let self, self.session === session, self.transport.isOpen else { return }
                self.shutCamera()
                self.report(false, "The camera stopped. Turn the camera on to try again.")
            }
        })
        observations.append(center.addObserver(forName: .AVCaptureSessionWasInterrupted, object: session, queue: nil) { [weak self] _ in
            self?.queue.async { [weak self] in
                guard let self, self.session === session else { return }
                self.interrupted = true
                self.shutEncoder()
                self.preview.offer(nil)
                self.report(false, "The camera is temporarily unavailable.")
            }
        })
        observations.append(center.addObserver(forName: .AVCaptureSessionInterruptionEnded, object: session, queue: nil) { [weak self] _ in
            self?.queue.async { [weak self] in
                guard let self, self.session === session, self.transport.isOpen else { return }
                self.interrupted = false
                self.forceFresh = true
                if !session.isRunning { session.startRunning() }
                self.report(session.isRunning, nil)
            }
        })
    }

    private func shutCamera() {
        observations.forEach { NotificationCenter.default.removeObserver($0) }
        observations.removeAll()
        output?.setSampleBufferDelegate(nil, queue: nil)
        session?.stopRunning()
        session = nil
        output = nil
        input = nil
        interrupted = false
        shutEncoder()
        preview.offer(nil)
        report(false, nil)
    }

    private func report(_ running: Bool, _ error: String?) {
        stateRevision &+= 1
        state(stateRevision, running, error)
    }

    private func shutEncoder() {
        generation &+= 1
        if let encoder {
            VTCompressionSessionInvalidate(encoder)
            self.encoder = nil
        }
        scaler.clearCaches()
        encodedSize = nil
        pending.removeAll(keepingCapacity: true)
        forceFresh = true
    }

    private func makeEncoder(width: Int32, height: Int32) throws {
        shutEncoder()
        var made: VTCompressionSession?
        let attributes: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height,
            kCVPixelBufferMetalCompatibilityKey as String: true,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:]
        ]
        try check(VTCompressionSessionCreate(allocator: kCFAllocatorDefault, width: width, height: height,
            codecType: kCMVideoCodecType_H264, encoderSpecification: nil, imageBufferAttributes: attributes as CFDictionary,
            compressedDataAllocator: nil, outputCallback: nil, refcon: nil, compressionSessionOut: &made))
        guard let made else { throw CallVideoFailure.codec }
        encoder = made
        do {
            try property(made, kVTCompressionPropertyKey_RealTime, kCFBooleanTrue)
            try property(made, kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse)
            try property(made, kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_Baseline_3_1)
            try property(made, kVTCompressionPropertyKey_AverageBitRate, NSNumber(value: policy.rate))
            try property(made, kVTCompressionPropertyKey_ExpectedFrameRate, NSNumber(value: 30))
            try property(made, kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, NSNumber(value: 3_600))
            try check(VTCompressionSessionPrepareToEncodeFrames(made))
            encodedSize = (width, height)
        } catch { shutEncoder(); throw error }
    }

    private func check(_ status: OSStatus) throws { if status != noErr { throw CallVideoFailure.video(status) } }
    private func property(_ session: VTCompressionSession, _ key: CFString, _ value: CFTypeRef) throws {
        try check(VTSessionSetProperty(session, key: key, value: value))
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard output === self.output, !interrupted, transport.isOpen,
              let pixels = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        preview.offer(CallVideoFrame(pixels: pixels, mirrored: front))
        do {
            if frames % 15 == 0 {
                let before = policy.tier
                let rate = policy.rate
                policy.update(transport.rate())
                if before != policy.tier { shutEncoder() }
                else if rate != policy.rate, let encoder {
                    try property(encoder, kVTCompressionPropertyKey_AverageBitRate, NSNumber(value: policy.rate))
                }
            }
            frames = (frames + 1) % 15
            let size = policy.size(portrait: CVPixelBufferGetHeight(pixels) > CVPixelBufferGetWidth(pixels))
            if encoder == nil || encodedSize?.width != size.width || encodedSize?.height != size.height {
                try makeEncoder(width: size.width, height: size.height)
            }
            if transport.wantsRefresh() { forceFresh = true }
            guard pending.count < 2, let encoder else { return }
            guard let pool = VTCompressionSessionGetPixelBufferPool(encoder) else { throw CallVideoFailure.codec }
            var scaled: CVPixelBuffer?
            let allocated = CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &scaled)
            guard allocated == kCVReturnSuccess, let scaled else { throw CallVideoFailure.video(allocated) }
            scale(pixels, into: scaled)
            let ticks = clock.ticks(nanoseconds: DispatchTime.now().uptimeNanoseconds)
            let properties = forceFresh ? [kVTEncodeFrameOptionKey_ForceKeyFrame as String: true] as CFDictionary : nil
            let current = generation
            let picture = nextPicture
            nextPicture &+= 1
            pending.insert(picture)
            var flags: VTEncodeInfoFlags = []
            let status = VTCompressionSessionEncodeFrame(encoder, imageBuffer: scaled,
                presentationTimeStamp: CMTime(value: Int64(ticks), timescale: 90_000),
                duration: CMTime(value: 1, timescale: 30), frameProperties: properties, infoFlagsOut: &flags) { [weak self] status, flags, sample in
                guard let self else { return }
                self.queue.async { [weak self] in
                    guard let self, self.generation == current else { return }
                    self.pending.remove(picture)
                    guard self.transport.isOpen else { return }
                    guard status == noErr, !flags.contains(.frameDropped), let sample, CMSampleBufferDataIsReady(sample) else {
                        self.forceFresh = true
                        return
                    }
                    do { self.transport.show(try Self.encoded(sample), ticks90k: ticks) }
                    catch { self.forceFresh = true }
                }
            }
            if status != noErr || flags.contains(.frameDropped) {
                pending.remove(picture)
                forceFresh = true
                try check(status)
            } else { forceFresh = false }
        } catch {
            // Keep receiving the peer; an explicit camera retry reopens local capture.
            shutCamera()
            report(false, error.localizedDescription)
        }
    }

    private func scale(_ source: CVPixelBuffer, into target: CVPixelBuffer) {
        let image = CIImage(cvPixelBuffer: source)
        let width = CGFloat(CVPixelBufferGetWidth(target)), height = CGFloat(CVPixelBufferGetHeight(target))
        let ratio = max(width / image.extent.width, height / image.extent.height)
        let enlarged = image.transformed(by: CGAffineTransform(scaleX: ratio, y: ratio))
        let crop = CGRect(x: (enlarged.extent.width - width) / 2, y: (enlarged.extent.height - height) / 2, width: width, height: height)
        let fitted = enlarged.cropped(to: crop).transformed(by: CGAffineTransform(translationX: -crop.minX, y: -crop.minY))
        scaler.render(fitted, to: target, bounds: CGRect(x: 0, y: 0, width: width, height: height), colorSpace: colorSpace)
    }

    private static func encoded(_ sample: CMSampleBuffer) throws -> Data {
        guard let format = CMSampleBufferGetFormatDescription(sample), let block = CMSampleBufferGetDataBuffer(sample) else {
            throw CallVideoFailure.codec
        }
        let length = CMBlockBufferGetDataLength(block)
        guard length > 0, length <= CallVideoWire.maximumPictureSize else { throw CallVideoWire.Invalid.picture }
        var data = Data(count: length)
        let copied = data.withUnsafeMutableBytes { into in
            CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: into.baseAddress!)
        }
        guard copied == noErr else { throw CallVideoFailure.video(copied) }
        var count = 0
        var lengthSize: Int32 = 0
        let status = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, parameterSetIndex: 0, parameterSetPointerOut: nil,
            parameterSetSizeOut: nil, parameterSetCountOut: &count, nalUnitHeaderLengthOut: &lengthSize)
        guard status == noErr, (2...16).contains(count) else { throw CallVideoFailure.codec }
        var sets: [Data] = []
        for index in 0..<count {
            var pointer: UnsafePointer<UInt8>?
            var size = 0
            let status = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, parameterSetIndex: index, parameterSetPointerOut: &pointer,
                parameterSetSizeOut: &size, parameterSetCountOut: nil, nalUnitHeaderLengthOut: nil)
            guard status == noErr, let pointer, size > 0, size <= 65_536 else { throw CallVideoFailure.codec }
            sets.append(Data(bytes: pointer, count: size))
        }
        guard sets.contains(where: { $0.first.map { $0 & 31 == 7 } ?? false }),
              sets.contains(where: { $0.first.map { $0 & 31 == 8 } ?? false }) else { throw CallVideoFailure.codec }
        return try CallVideoWire.annexB(data, lengthSize: Int(lengthSize), parameterSets: sets)
    }
}
#endif
