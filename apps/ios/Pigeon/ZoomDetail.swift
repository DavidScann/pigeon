import Foundation

/// A larger thumbnail with capped input and output dimensions. ImageIO does not expose Android's
/// memory-bounded region decoder; images beyond these limits keep the existing 4000-pixel base.
enum ZoomDetail {
    static let baseEdge = 4000
    static let sourceEdge = 16_384
    static let sourcePixels = 32_000_000
    static let sourceBytes = 32_000_000
    static let outputEdge = 8192
    static let outputPixels = 20_000_000
    static let outputBytes = 80_000_000

    struct Source: Equatable, Sendable {
        let file: URL
        let generation: Int
    }

    struct Facts {
        var width: Int, height: Int
        var bytes: Int
        var orientation = 1, depth = 8, frames = 1
        var type = "public.jpeg"
        var ordinaryColor = true
    }

    struct Plan {
        let width: Int, height: Int, edge: Int

        func accepts(width: Int, height: Int, rowBytes: Int, bits: Int) -> Bool {
            width > 0 && height > 0 && width <= edge && height <= edge
                && width <= outputPixels / height && rowBytes > 0
                && rowBytes >= width && height <= outputBytes / rowBytes
                && (1...8).contains(bits)
                && sameShape(width, height, self.width, self.height)
        }
    }

    /// No metadata I/O or larger decode for a usual photo, or until its base pixels are enlarged.
    static func needed(base: Int, displayed: Double, zoom: Double) -> Bool {
        base >= baseEdge && base <= baseEdge + 1 && displayed.isFinite && zoom.isFinite
            && zoom > 1.01 && displayed > Double(base) * 1.1
    }

    static func plan(_ facts: Facts, baseWidth: Int, baseHeight: Int) -> Plan? {
        guard facts.width > 0, facts.height > 0, facts.width <= sourceEdge, facts.height <= sourceEdge,
              facts.width <= sourcePixels / facts.height, facts.bytes > 0, facts.bytes <= sourceBytes,
              (1...8).contains(facts.orientation), (1...8).contains(facts.depth), facts.frames == 1,
              facts.ordinaryColor, ["public.jpeg", "public.png", "public.heic", "public.heif"].contains(facts.type),
              baseWidth > 0, baseHeight > 0, max(baseWidth, baseHeight) >= baseEdge,
              max(baseWidth, baseHeight) <= baseEdge + 1 else { return nil }
        let turned = facts.orientation >= 5
        let width = turned ? facts.height : facts.width, height = turned ? facts.width : facts.height
        guard sameShape(width, height, baseWidth, baseHeight) else { return nil }
        let longest = max(width, height)
        let scale = min(1, sqrt(Double(outputPixels) / (Double(width) * Double(height))))
        var edge = min(outputEdge, Int((Double(longest) * scale).rounded(.down)))
        // ImageIO may round the short edge upward. Budget for that too.
        while edge > 0 {
            let ratio = Double(edge) / Double(longest)
            let w = Int(ceil(Double(width) * ratio)), h = Int(ceil(Double(height) * ratio))
            if w <= outputPixels / max(1, h) { break }
            edge -= 1
        }
        guard Double(edge) > Double(max(baseWidth, baseHeight)) * 1.1 else { return nil }
        return Plan(width: width, height: height, edge: edge)
    }

    private static func sameShape(_ w: Int, _ h: Int, _ x: Int, _ y: Int) -> Bool {
        guard w > 0, h > 0, x > 0, y > 0 else { return false }
        // Two thumbnail roundings must not reject a very thin panorama.
        return abs(Double(w) * Double(y) - Double(x) * Double(h))
            <= 2 * Double(max(w, h) + max(x, y))
    }
}

/// One queue for the whole gallery, including cancelled pages. A running ImageIO call cannot be
/// interrupted; cancelled jobs discard their result and queued jobs never begin decoding.
final class ZoomDetailJob: @unchecked Sendable {
    private static let worker = DispatchQueue(label: "Pigeon.photo-detail", qos: .userInitiated)
    private let lock = NSLock()
    private var cancelled = false

    var wanted: Bool {
        lock.lock()
        defer { lock.unlock() }
        return !cancelled
    }

    func cancel() {
        lock.lock()
        cancelled = true
        lock.unlock()
    }

    static func start<Output: Sendable>(decode: @escaping @Sendable (ZoomDetailJob) -> Output?,
                                       receive: @escaping @MainActor @Sendable (ZoomDetailJob, Output?) -> Void) -> ZoomDetailJob {
        let job = ZoomDetailJob()
        worker.async {
            guard job.wanted else { return }
            let output = decode(job)
            guard job.wanted else { return }
            // Finish delivery before another decode can allocate a raster. The main thread never
            // waits for this queue, and stale results cannot accumulate in its callback queue.
            DispatchQueue.main.sync {
                MainActor.assumeIsolated {
                    if job.wanted { receive(job, output) }
                }
            }
        }
        return job
    }
}
