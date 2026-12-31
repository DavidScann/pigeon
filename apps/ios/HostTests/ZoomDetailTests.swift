import Foundation

@main enum ZoomDetailTests {
    private static func check(_ result: Bool, _ message: String) { precondition(result, message) }

    @MainActor static func main() async {
        bounds()
        orientations()
        sweep()
        await cancellation()
        await scroller()
        print("Zoom detail: bounds, 8 orientations, 30000 plans, serialized cancellation and production Scroller lifecycle checks passed")
    }

    private static func bounds() {
        let facts = ZoomDetail.Facts(width: 6000, height: 4000, bytes: 12_000_000)
        let plan = ZoomDetail.plan(facts, baseWidth: 4000, baseHeight: 2667)!
        check(plan.edge > 5400 && plan.edge < 5500, "24 MP is sampled to at most 20 MP")
        check(ZoomDetail.plan(.init(width: 8000, height: 2000, bytes: 2_000_000), baseWidth: 4000, baseHeight: 1000)?.edge == 8000,
              "a bounded 16 MP panorama can reach its original resolution")
        check(ZoomDetail.plan(.init(width: 16000, height: 2000, bytes: 2_000_000), baseWidth: 4000, baseHeight: 500)?.edge == 8192,
              "very long originals stop at 8192")
        for width in [1, 1200, 3999, 4000, 4096, 4400] {
            check(ZoomDetail.plan(.init(width: width, height: width, bytes: 100), baseWidth: 4000, baseHeight: 4000) == nil,
                  "ordinary photos and tiny improvements allocate no second raster")
        }
        for bad in [-1, 0, Int.max] {
            var f = facts; f.width = bad
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "bad width")
            f = facts; f.height = bad
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "bad height")
            f = facts; f.bytes = bad
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "bad file bytes")
        }
        var f = facts; f.width = 8000; f.height = 6000
        check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 3000) == nil, "48 MP inputs do not reach ImageIO")
        f = facts; f.bytes = ZoomDetail.sourceBytes + 1
        check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "compressed input cap")
        for depth in [0, 10, 16, 32, Int.max] {
            f = facts; f.depth = depth
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "high-depth or unknown inputs stay on base")
        }
        for frames in [0, 2, 200, Int.max] {
            f = facts; f.frames = frames
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "animations and image collections stay on base")
        }
        for type in ["com.compuserve.gif", "org.webmproject.webp", "public.tiff", "public.camera-raw-image", "other"] {
            f = facts; f.type = type
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "unsupported decoder")
        }
        for type in ["public.jpeg", "public.png", "public.heic", "public.heif"] {
            f = facts; f.type = type
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) != nil, "bounded ordinary still types")
        }
        f = facts; f.ordinaryColor = false
        check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "unusual color models stay on base")
        check(ZoomDetail.plan(facts, baseWidth: 4000, baseHeight: 4000) == nil, "unrelated source cannot replace a base")
        check(ZoomDetail.plan(facts, baseWidth: 1200, baseHeight: 800) == nil, "preview cannot initiate larger detail")
        check(ZoomDetail.needed(base: 4000, displayed: 6000, zoom: 5), "zoomed base is visibly enlarged")
        for edge in [0, 1000, 3999, 8192, Int.max] {
            check(!ZoomDetail.needed(base: edge, displayed: 30000, zoom: 6), "only the established 4000 base can expand")
        }
        for shown in [0, 4000, 4400, Double.nan, .infinity] {
            check(!ZoomDetail.needed(base: 4000, displayed: shown, zoom: 6), "no work until enlarged, with finite geometry")
        }
        for zoom in [0, 1, 1.01, Double.nan, .infinity] {
            check(!ZoomDetail.needed(base: 4000, displayed: 9000, zoom: zoom), "no work at rest or invalid zoom")
        }
        check(plan.accepts(width: 5400, height: 3600, rowBytes: 21600, bits: 8), "bounded transformed output")
        check(!plan.accepts(width: 6000, height: 4000, rowBytes: 24000, bits: 8), "oversized decoder output refused")
        check(!plan.accepts(width: 5400, height: 3600, rowBytes: Int.max, bits: 8), "row padding budget cannot overflow")
        check(!plan.accepts(width: 5400, height: 3600, rowBytes: 43200, bits: 16), "high-depth decoder output refused")
        check(!plan.accepts(width: 5400, height: 5400, rowBytes: 21600, bits: 8), "output aspect must agree")
    }

    private static func orientations() {
        for orientation in 1...8 {
            var f = ZoomDetail.Facts(width: 6000, height: 4000, bytes: 1000)
            f.orientation = orientation
            let turned = orientation >= 5
            let plan = ZoomDetail.plan(f, baseWidth: turned ? 2667 : 4000, baseHeight: turned ? 4000 : 2667)!
            check(plan.width == (turned ? 4000 : 6000) && plan.height == (turned ? 6000 : 4000), "EXIF display dimensions, including mirrors")
            check(plan.accepts(width: turned ? 3600 : 5400, height: turned ? 5400 : 3600, rowBytes: turned ? 14400 : 21600, bits: 8),
                  "ImageIO's upright transformed raster agrees")
            check(ZoomDetail.plan(f, baseWidth: turned ? 4000 : 2667, baseHeight: turned ? 2667 : 4000) == nil,
                  "untransformed or differently oriented base is refused")
        }
        for orientation in [-1, 0, 9, Int.max] {
            var f = ZoomDetail.Facts(width: 6000, height: 4000, bytes: 1000); f.orientation = orientation
            check(ZoomDetail.plan(f, baseWidth: 4000, baseHeight: 2667) == nil, "unknown EXIF orientation")
        }
    }

    private static func sweep() {
        var random: UInt64 = 12983
        for _ in 0..<30000 {
            random = random &* 6364136223846793005 &+ 1
            let width = Int(random % 20000) + 1
            random = random &* 6364136223846793005 &+ 1
            let height = Int(random % 20000) + 1
            let scale = min(1, 4000 / Double(max(width, height)))
            let baseWidth = max(1, Int((Double(width) * scale).rounded()))
            let baseHeight = max(1, Int((Double(height) * scale).rounded()))
            guard let plan = ZoomDetail.plan(.init(width: width, height: height, bytes: 100), baseWidth: baseWidth, baseHeight: baseHeight) else { continue }
            check(width * height <= ZoomDetail.sourcePixels && max(width, height) <= ZoomDetail.sourceEdge, "source safety across dimensions")
            check(plan.edge <= ZoomDetail.outputEdge && plan.edge <= max(width, height), "no edge expansion or upscaling")
            let ratio = Double(plan.edge) / Double(max(width, height))
            let w = Int(ceil(Double(width) * ratio)), h = Int(ceil(Double(height) * ratio))
            check(w * h <= ZoomDetail.outputPixels, "rounded thumbnail area stays inside budget")
        }
    }

    @MainActor private static func drain() async {
        await withCheckedContinuation { continuation in
            _ = ZoomDetailJob.start(decode: { _ in 1 }, receive: { _, _ in continuation.resume() })
        }
    }

    @MainActor private static func cancellation() async {
        let first = ZoomDetailDecoder(6000, hold: true), queued = ZoomDetailDecoder()
        let a = ZoomDetailJob.start(decode: { _ in first.read().map { $0.width } }, receive: { _, _ in preconditionFailure("cancelled running job delivered") })
        await first.entered.wait()
        let b = ZoomDetailJob.start(decode: { _ in queued.read().map { $0.width } }, receive: { _, _ in preconditionFailure("cancelled queued job delivered") })
        check(queued.count == 0, "shared worker serializes pages")
        b.cancel(); a.cancel(); first.release()
        await drain()
        check(queued.count == 0 && !a.wanted && !b.wanted, "cancelled queued decodes do not run")
    }

    @MainActor private static func viewer(_ image: UIImage, _ source: ZoomDetail.Source, allowed: @escaping () -> Bool = { true }) -> Scroller {
        let view = Scroller(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        view.window = UIWindow()
        view.configure(image, source: source, enabled: true, allowed: allowed)
        view.zoomScale = 5
        view.scrollViewDidEndZooming(view, with: view.picture, atScale: 5)
        return view
    }

    @MainActor private static func scroller() async {
        let base = UIImage(cgImage: CGImage(4000, 2667))
        let file = URL(fileURLWithPath: "/synthetic/first.jpg")
        let source = ZoomDetail.Source(file: file, generation: 1)
        let ready = ZoomDetailDecoder()
        ZoomDetailImageIO.set(ready, for: file)
        let shown = viewer(base, source)
        await ready.entered.wait(); await drain()
        check(shown.picture.image?.cgImage?.width == 6000, "settled enlargement gets detail")
        shown.contentOffset = CGPoint(x: 92, y: 148)
        shown.configure(base, source: source, enabled: true, allowed: { true })
        check(shown.picture.image?.cgImage?.width == 6000 && shown.zoomScale == 5 && shown.contentOffset == CGPoint(x: 92, y: 148),
              "ordinary SwiftUI refresh preserves detail and zoom position")
        shown.scrollViewWillBeginDragging(shown)
        shown.scrollViewDidEndDragging(shown, willDecelerate: false)
        check(ready.count == 1, "panning a held detail does not decode again")
        shown.setZoomScale(1, animated: false)
        check(shown.picture.image === base && !shown.isScrollEnabled, "zooming out releases detail and restores gallery gestures")
        shown.close()
        check(shown.picture.image == nil, "teardown removes all view-owned image references")

        for event in 0..<6 {
            let blocked = ZoomDetailDecoder(6100 + event, hold: true)
            ZoomDetailImageIO.set(blocked, for: file)
            let view = viewer(base, source)
            await blocked.entered.wait()
            switch event {
            case 0: view.configure(base, source: source, enabled: false, allowed: { true }) // swipe away
            case 1: view.suspend() // lock, busy, background or protected data
            case 2: view.close() // dismissal
            case 3: view.setZoomScale(1, animated: false)
            case 4: view.window = nil; view.didMoveToWindow()
            default: view.memoryWarning()
            }
            blocked.release(); await drain()
            check(!view.picture.shown.contains(6100 + event), "stale result cannot survive lifecycle event")
            check(event == 2 ? view.picture.image == nil : view.picture.image === base, "lifecycle event drops detail")
            view.close()
        }

        let old = ZoomDetailDecoder(6200, hold: true), next = ZoomDetailDecoder(6400)
        ZoomDetailImageIO.set(old, for: file)
        let otherFile = URL(fileURLWithPath: "/synthetic/next.jpg")
        let other = ZoomDetail.Source(file: otherFile, generation: 1)
        ZoomDetailImageIO.set(next, for: otherFile)
        let swiped = viewer(base, source)
        await old.entered.wait()
        swiped.configure(base, source: other, enabled: true, allowed: { true })
        check(swiped.zoomScale == 1, "a reused view starts the next file at its fit scale")
        swiped.zoomScale = 5
        swiped.scrollViewDidEndZooming(swiped, with: swiped.picture, atScale: 5)
        old.release(); await next.entered.wait(); await drain()
        check(!swiped.picture.shown.contains(6200) && swiped.picture.image?.cgImage?.width == 6400, "cross-swipe old decode cannot overwrite successor")
        swiped.close()

        // A generation change at the same URL is a different owner, including account A -> B -> A.
        let account = ZoomDetailDecoder(6500, hold: true)
        ZoomDetailImageIO.set(account, for: file)
        let changed = viewer(base, source)
        await account.entered.wait()
        changed.configure(base, source: .init(file: file, generation: 3), enabled: false, allowed: { false })
        account.release(); await drain()
        check(!changed.picture.shown.contains(6500), "old account work is rejected at a reused path")
        changed.close()

        // Dynamic privacy validation rejects a callback even before the representable is refreshed.
        var unlocked = true
        let locked = ZoomDetailDecoder(6600, hold: true)
        ZoomDetailImageIO.set(locked, for: file)
        let guarded = viewer(base, source, allowed: { unlocked })
        await locked.entered.wait(); unlocked = false
        locked.release(); await drain()
        check(guarded.picture.image === base, "lock predicate is checked again at delivery")
        guarded.close()

        let skip = ZoomDetailDecoder()
        ZoomDetailImageIO.set(skip, for: file)
        let small = viewer(UIImage(cgImage: CGImage(3999, 2000)), source)
        let moving = viewer(UIImage(cgImage: CGImage(4000, 2667), frames: [base, base]), source)
        try? await Task.sleep(nanoseconds: 180_000_000); await drain()
        check(skip.count == 0 && moving.picture.image?.images?.count == 2, "ordinary photos and animations allocate no detail and keep their images")
        small.close(); moving.close()

        let missing = ZoomDetailDecoder(nil)
        ZoomDetailImageIO.set(missing, for: file)
        let failed = viewer(base, source)
        await missing.entered.wait(); await drain()
        failed.scrollViewDidEndZooming(failed, with: failed.picture, atScale: 5)
        try? await Task.sleep(nanoseconds: 180_000_000); await drain()
        check(missing.count == 1 && failed.picture.image === base, "failed or unsupported files retain base without a repeated decode loop")
        failed.close()
    }
}
