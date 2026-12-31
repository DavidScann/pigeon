import Foundation

// Tiny UIKit doubles for executing the production Scroller's decisions on Linux. No image bytes,
// accounts or devices: the ImageIO boundary supplies an immutable synthetic raster description.
final class CGImage: Sendable {
    let width: Int, height: Int
    init(_ width: Int, _ height: Int) { self.width = width; self.height = height }
}

final class UIImage: Sendable {
    let cgImage: CGImage?
    let images: [UIImage]?
    init(cgImage: CGImage, frames: [UIImage]? = nil) { self.cgImage = cgImage; self.images = frames }
}

@MainActor class UIView: NSObject {
    enum ContentMode { case scaleAspectFit }
    var contentMode = ContentMode.scaleAspectFit
    var frame: CGRect
    var bounds: CGRect
    var window: UIWindow?
    init(frame: CGRect) { self.frame = frame; self.bounds = CGRect(origin: .zero, size: frame.size) }
    override convenience init() { self.init(frame: .zero) }
    func addSubview(_ view: UIView) {}
    func addGestureRecognizer(_ recognizer: UITapGestureRecognizer) {}
    func didMoveToWindow() {}
    func layoutSubviews() {}
}

@MainActor final class UIImageView: UIView {
    var shown: [Int] = []
    var image: UIImage? { didSet { shown.append(image?.cgImage?.width ?? 0) } }
}

@MainActor protocol UIScrollViewDelegate: AnyObject {}
@MainActor class UIScrollView: UIView {
    enum Adjustment { case never }
    weak var delegate: (any UIScrollViewDelegate)?
    var maximumZoomScale: CGFloat = 1, zoomScale: CGFloat = 1
    var showsVerticalScrollIndicator = true, showsHorizontalScrollIndicator = true
    var contentInsetAdjustmentBehavior = Adjustment.never
    var isScrollEnabled = false, isDragging = false, isDecelerating = false, isZooming = false
    var contentSize = CGSize.zero, contentOffset = CGPoint.zero
    func setZoomScale(_ scale: CGFloat, animated: Bool) {
        zoomScale = scale
        (delegate as? Scroller)?.scrollViewDidZoom(self)
    }
    func zoom(to rect: CGRect, animated: Bool) { zoomScale = bounds.width / rect.width }
}

@MainActor final class UITapGestureRecognizer {
    var numberOfTapsRequired = 1
    init(target: AnyObject, action: String) {}
    func require(toFail: UITapGestureRecognizer) {}
    func location(in: UIView) -> CGPoint { .zero }
}

@MainActor final class UIWindow { let screen = UIScreen() }
@MainActor final class UIScreen { let scale: CGFloat = 3 }
@MainActor final class ZoomDetailPrivacy {}
enum UIApplication {
    static let willResignActiveNotification = Notification.Name("inactive")
    static let protectedDataWillBecomeUnavailableNotification = Notification.Name("protected")
    static let didReceiveMemoryWarningNotification = Notification.Name("memory")
}

extension NotificationCenter {
    func addObserver(_ observer: Any, selector: String, name: Notification.Name, object: Any?) {}
}

/// A latch usable from either the serial decoder or the test actor, without blocking the actor.
final class ZoomDetailLatch: @unchecked Sendable {
    private let lock = NSLock()
    private var signalled = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func signal() {
        lock.lock()
        signalled = true
        let waiting = waiters
        waiters.removeAll()
        lock.unlock()
        waiting.forEach { $0.resume() }
    }

    func wait() async {
        await withCheckedContinuation { continuation in
            lock.lock()
            if signalled { lock.unlock(); continuation.resume() }
            else { waiters.append(continuation); lock.unlock() }
        }
    }
}

final class ZoomDetailDecoder: @unchecked Sendable {
    let entered = ZoomDetailLatch()
    let output: CGImage?
    private let gate: DispatchSemaphore?
    private let lock = NSLock()
    private var calls = 0

    init(_ width: Int? = 6000, _ height: Int = 4000, hold: Bool = false) {
        output = width.map { CGImage($0, height) }
        gate = hold ? DispatchSemaphore(value: 0) : nil
    }
    var count: Int { lock.lock(); defer { lock.unlock() }; return calls }
    func release() { gate?.signal() }
    func read() -> CGImage? {
        lock.lock(); calls += 1; lock.unlock()
        entered.signal()
        gate?.wait()
        return output
    }
}

enum ZoomDetailImageIO {
    struct Bitmap: Sendable { let image: CGImage }
    private final class Registry: @unchecked Sendable {
        let lock = NSLock()
        var entries: [URL: ZoomDetailDecoder] = [:]
    }
    private static let registry = Registry()

    static func set(_ decoder: ZoomDetailDecoder, for file: URL) {
        registry.lock.lock(); defer { registry.lock.unlock() }
        registry.entries[file] = decoder
    }
    static func read(_ file: URL, baseWidth: Int, baseHeight: Int, job: ZoomDetailJob) -> Bitmap? {
        registry.lock.lock()
        let decoder = registry.entries[file]
        registry.lock.unlock()
        return decoder?.read().map { Bitmap(image: $0) }
    }
}
