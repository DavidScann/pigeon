#if os(iOS)
import AVFoundation
import SwiftUI
import UIKit

enum CallVideoFailure: LocalizedError {
    case handle, permission, camera, codec, video(OSStatus)

    var errorDescription: String? {
        switch self {
        case .handle: return "This call has ended."
        case .permission: return "Allow Pigeon to use the camera in Settings to send video."
        case .camera: return "The camera is unavailable."
        case .codec, .video: return "Video is temporarily unavailable. Turn the camera on to try again."
        }
    }
}

/// Direct-call video only. The call owner retains the Rust handle and owns camera signaling;
/// this object owns camera capture, H.264 and rendering. `stop()` drains C calls before it
/// returns, so the owner can immediately release the handle. No audio session is changed.
@MainActor final class CallVideo: ObservableObject {
    @Published private(set) var cameraOn = false
    @Published private(set) var hasRemote = false
    @Published private(set) var error: String?
    fileprivate let local = CallVideoSurface()
    fileprivate let remote = CallVideoSurface()
    private var transport: CallVideoTransport?
    private var capture: CallVideoCapture?
    private var receiver: CallVideoReceiver?
    private var localBox: CallVideoMailbox?
    private var remoteBox: CallVideoMailbox?
    private var observations: [NSObjectProtocol] = []
    private var generation: UInt64 = 0
    private var cameraRevision: UInt64 = 0
    private var captureStateRevision: UInt64 = 0
    private var wantsCamera = false
    private var active = true
    private var orientation: AVCaptureVideoOrientation = .portrait
    private var watchesOrientation = false

    init() {}

    func start(handle: UInt64, camera: Bool) async throws {
        stop()
        guard handle != 0 else { throw CallVideoFailure.handle }
        try Task.checkCancellation()
        let current = generation
        let transport = CallVideoTransport(handle: handle, bridge: .native)
        let local = CallVideoMailbox { [weak self] frame in
            guard let self, self.generation == current, self.active, self.wantsCamera else { return }
            self.local.frame = frame
        }
        let remote = CallVideoMailbox { [weak self] frame in
            guard let self, self.generation == current, self.active else { return }
            self.remote.frame = frame
            if self.hasRemote != (frame != nil) { self.hasRemote = frame != nil }
        }
        let capture = CallVideoCapture(transport: transport, preview: local) { [weak self] revision, running, error in
            Task { @MainActor [weak self] in
                guard let self, self.generation == current, revision > self.captureStateRevision else { return }
                self.captureStateRevision = revision
                self.cameraOn = running && self.wantsCamera && self.active
                if running { self.error = nil }
                if let error, self.wantsCamera, self.active { self.error = error; self.local.frame = nil }
            }
        }
        let receiver = CallVideoReceiver(transport: transport, display: remote)
        (self.transport, self.capture, self.receiver, localBox, remoteBox) = (transport, capture, receiver, local, remote)
        active = UIApplication.shared.applicationState == .active
        local.setEnabled(active)
        remote.setEnabled(active)
        receiver.setActive(active)
        observe()
        updateOrientation()
        receiver.start()
        do { try await self.camera(camera) }
        catch {
            if self.transport === transport { stop() }
            throw error
        }
    }

    func camera(_ on: Bool) async throws {
        guard let capture, let transport, transport.isOpen else { throw CallVideoFailure.handle }
        cameraRevision &+= 1
        let revision = cameraRevision
        let current = generation
        wantsCamera = on
        error = nil
        if !on {
            transport.sendCamera(false)
            cameraOn = false
            localBox?.discard()
            local.frame = nil
            try await capture.camera(false, orientation: orientation)
            return
        }
        do {
            let allowed: Bool
            switch AVCaptureDevice.authorizationStatus(for: .video) {
            case .authorized: allowed = true
            case .notDetermined: allowed = await AVCaptureDevice.requestAccess(for: .video)
            default: allowed = false
            }
            // Permission sheets and camera startup can outlive an off/stop/new-call action.
            guard current == generation, revision == cameraRevision else { return }
            try Task.checkCancellation()
            guard allowed else { throw CallVideoFailure.permission }
            guard active else { return }
            transport.sendCamera(true)
            try await capture.camera(true, orientation: orientation)
            guard current == generation, revision == cameraRevision else { return }
            try Task.checkCancellation()
            cameraOn = true
        } catch {
            if current == generation, revision == cameraRevision {
                wantsCamera = false
                cameraOn = false
                transport.sendCamera(false)
                localBox?.discard()
                local.frame = nil
                capture.stop()
                self.error = error is CancellationError ? nil : error.localizedDescription
            }
            throw error
        }
    }

    func flip() { capture?.flip() }

    func stop() {
        generation &+= 1
        cameraRevision &+= 1
        transport?.close()
        localBox?.invalidate()
        remoteBox?.invalidate()
        capture?.stop()
        receiver?.setActive(false)
        (transport, capture, receiver, localBox, remoteBox) = (nil, nil, nil, nil, nil)
        observations.forEach { NotificationCenter.default.removeObserver($0) }
        observations.removeAll()
        if watchesOrientation { UIDevice.current.endGeneratingDeviceOrientationNotifications(); watchesOrientation = false }
        wantsCamera = false
        captureStateRevision = 0
        cameraOn = false
        hasRemote = false
        error = nil
        local.frame = nil
        remote.frame = nil
    }

    deinit {
        transport?.close()
        localBox?.invalidate()
        remoteBox?.invalidate()
        capture?.stop()
        observations.forEach { NotificationCenter.default.removeObserver($0) }
        if watchesOrientation { Task { @MainActor in UIDevice.current.endGeneratingDeviceOrientationNotifications() } }
    }

    private func observe() {
        let current = generation
        UIDevice.current.beginGeneratingDeviceOrientationNotifications()
        watchesOrientation = true
        let center = NotificationCenter.default
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification] {
            observations.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    guard let self, self.generation == current else { return }
                    self.setActive(UIApplication.shared.applicationState == .active)
                }
            })
        }
        observations.append(center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.generation == current else { return }
                self.setActive(UIApplication.shared.applicationState == .active)
            }
        })
        observations.append(center.addObserver(forName: UIDevice.orientationDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.generation == current else { return }
                self.updateOrientation()
            }
        })
    }

    private func setActive(_ active: Bool) {
        guard self.active != active, transport != nil else { return }
        self.active = active
        cameraRevision &+= 1
        receiver?.setActive(active)
        localBox?.setEnabled(active)
        remoteBox?.setEnabled(active)
        if !active {
            transport?.sendCamera(false)
            capture?.stop()
            cameraOn = false
            hasRemote = false
            local.frame = nil
            remote.frame = nil
        } else {
            updateOrientation()
            if wantsCamera {
                let current = generation
                Task { [weak self] in
                    guard let self, self.generation == current, self.wantsCamera, self.active else { return }
                    try? await self.camera(true)
                }
            }
        }
    }

    private func updateOrientation() {
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .first(where: { $0.activationState == .foregroundActive }) else { return }
        rotate(scene.interfaceOrientation)
    }

    fileprivate func rotate(_ interface: UIInterfaceOrientation) {
        let next: AVCaptureVideoOrientation
        switch interface {
        case .portrait: next = .portrait
        case .portraitUpsideDown: next = .portraitUpsideDown
        case .landscapeLeft: next = .landscapeLeft
        case .landscapeRight: next = .landscapeRight
        default: return
        }
        guard orientation != next else { return }
        orientation = next
        capture?.rotate(next)
    }
}

struct CallVideoFrame: @unchecked Sendable {
    let pixels: CVPixelBuffer
    var mirrored = false
}

/// One pending image and one main-actor delivery, regardless of capture/decoder rate.
/// Disabling or invalidating releases retained camera surfaces even if the UI is busy.
final class CallVideoMailbox: @unchecked Sendable {
    private let lock = NSLock()
    private var latest: CallVideoFrame?
    private var scheduled = false
    private var enabled = true
    private var valid = true
    private let display: @MainActor @Sendable (CallVideoFrame?) -> Void

    init(display: @escaping @MainActor @Sendable (CallVideoFrame?) -> Void) { self.display = display }

    func offer(_ frame: CallVideoFrame?) {
        lock.lock()
        guard valid, enabled else { lock.unlock(); return }
        latest = frame
        let schedule = !scheduled
        scheduled = true
        lock.unlock()
        if schedule { Task { @MainActor [weak self] in self?.deliver() } }
    }

    func discard() { lock.lock(); latest = nil; lock.unlock() }
    func setEnabled(_ enabled: Bool) { lock.lock(); self.enabled = enabled; latest = nil; lock.unlock() }
    func invalidate() { lock.lock(); valid = false; latest = nil; lock.unlock() }

    @MainActor private func deliver() {
        lock.lock()
        let valid = self.valid && enabled
        let frame = latest
        latest = nil
        scheduled = false
        lock.unlock()
        if valid { display(frame) }
    }
}

@MainActor fileprivate final class CallVideoSurface: ObservableObject {
    @Published var frame: CallVideoFrame?
}

/// The peer's picture, with a mirrored local preview. Controls and the peer's camera-on
/// signaling belong to the call screen. Hiding/removing this view does not end a call.
@MainActor struct CallVideoView: View {
    @ObservedObject var video: CallVideo

    var body: some View {
        ZStack(alignment: .topTrailing) {
            CallVideoPlane(surface: video.remote, fill: false, rotation: { video.rotate($0) })
            if video.cameraOn {
                CallVideoPlane(surface: video.local, fill: true, rotation: { video.rotate($0) })
                    .frame(width: 104, height: 140)
                    .clipShape(RoundedRectangle(cornerRadius: 16))
                    .padding(16)
            }
        }
        .accessibilityHidden(true)
    }
}

@MainActor private struct CallVideoPlane: UIViewRepresentable {
    @ObservedObject var surface: CallVideoSurface
    let fill: Bool
    let rotation: (UIInterfaceOrientation) -> Void

    func makeUIView(context: Context) -> CallVideoDisplay {
        let view = CallVideoDisplay()
        view.rotation = rotation
        view.display.videoGravity = fill ? .resizeAspectFill : .resizeAspect
        return view
    }

    func updateUIView(_ view: CallVideoDisplay, context: Context) { view.show(surface.frame) }

    static func dismantleUIView(_ view: CallVideoDisplay, coordinator: ()) {
        view.rotation = nil
        view.show(nil)
    }
}

@MainActor private final class CallVideoDisplay: UIView {
    override class var layerClass: AnyClass { AVSampleBufferDisplayLayer.self }
    var display: AVSampleBufferDisplayLayer { layer as! AVSampleBufferDisplayLayer }
    var rotation: ((UIInterfaceOrientation) -> Void)?
    private var last: CVPixelBuffer?
    private var format: CMVideoFormatDescription?
    private var orientation = UIInterfaceOrientation.unknown

    override func layoutSubviews() {
        super.layoutSubviews()
        if let next = window?.windowScene?.interfaceOrientation, next != orientation {
            orientation = next
            rotation?(next)
        }
    }

    func show(_ frame: CallVideoFrame?) {
        guard let frame else {
            display.flushAndRemoveImage()
            last = nil
            format = nil
            return
        }
        guard last !== frame.pixels else { return }
        if display.status == .failed || display.requiresFlushToResumeDecoding { display.flushAndRemoveImage() }
        guard display.isReadyForMoreMediaData else { return }
        if format == nil || !CMVideoFormatDescriptionMatchesImageBuffer(format!, imageBuffer: frame.pixels) {
            var made: CMVideoFormatDescription?
            guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: kCFAllocatorDefault, imageBuffer: frame.pixels,
                formatDescriptionOut: &made) == noErr else { return }
            format = made
        }
        guard let format else { return }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: .zero, decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator: kCFAllocatorDefault, imageBuffer: frame.pixels, formatDescription: format,
            sampleTiming: &timing, sampleBufferOut: &sample) == noErr, let sample,
            let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true), CFArrayGetCount(attachments) > 0 else { return }
        let attachment = unsafeBitCast(CFArrayGetValueAtIndex(attachments, 0), to: CFMutableDictionary.self)
        CFDictionarySetValue(attachment, Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
            Unmanaged.passUnretained(kCFBooleanTrue).toOpaque())
        display.setAffineTransform(CGAffineTransform(scaleX: frame.mirrored ? -1 : 1, y: 1))
        display.enqueue(sample)
        last = frame.pixels
    }
}
#endif
