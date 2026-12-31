import Combine
import ImageIO
import UIKit

enum ZoomDetailImageIO {
    /// The worker transfers this immutable CGImage to UIKit, which wraps it on the main thread.
    struct Bitmap: @unchecked Sendable { let image: CGImage }

    static func read(_ file: URL, baseWidth: Int, baseHeight: Int, job: ZoomDetailJob) -> Bitmap? {
        autoreleasepool {
            guard job.wanted, file.isFileURL,
                  let attributes = try? FileManager.default.attributesOfItem(atPath: file.path),
                  attributes[.type] as? FileAttributeType == .typeRegular,
                  let bytes = attributes[.size] as? NSNumber, bytes.int64Value > 0,
                  bytes.int64Value <= Int64(ZoomDetail.sourceBytes) else { return nil }
            let open: [CFString: Any] = [kCGImageSourceShouldCache: false, kCGImageSourceShouldAllowFloat: false]
            guard let source = CGImageSourceCreateWithURL(file as CFURL, open as CFDictionary),
                  CGImageSourceGetCount(source) == 1,
                  let type = CGImageSourceGetType(source) as String?,
                  let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, open as CFDictionary) as? [CFString: Any],
                  let width = properties[kCGImagePropertyPixelWidth] as? NSNumber,
                  let height = properties[kCGImagePropertyPixelHeight] as? NSNumber,
                  let depth = properties[kCGImagePropertyDepth] as? NSNumber else { return nil }
            let color = properties[kCGImagePropertyColorModel] as? String
            let facts = ZoomDetail.Facts(width: width.intValue, height: height.intValue, bytes: bytes.intValue,
                orientation: (properties[kCGImagePropertyOrientation] as? NSNumber)?.intValue ?? 1,
                depth: depth.intValue, frames: CGImageSourceGetCount(source), type: type,
                ordinaryColor: color == (kCGImagePropertyColorModelRGB as String) || color == (kCGImagePropertyColorModelGray as String))
            guard let plan = ZoomDetail.plan(facts, baseWidth: baseWidth, baseHeight: baseHeight), job.wanted else { return nil }
            let options: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: plan.edge,
                kCGImageSourceShouldCacheImmediately: true,
                kCGImageSourceShouldAllowFloat: false
            ]
            // Request only a bounded thumbnail, after rejecting unsupported/oversized originals.
            // The 80 MB output cap excludes ImageIO's private codec workspace: the 32 MP, 8-bit
            // input cap bounds the source too. No full-raster creation or compressed Data copy.
            guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
                  job.wanted, image.bitsPerPixel <= 32,
                  plan.accepts(width: image.width, height: image.height, rowBytes: image.bytesPerRow, bits: image.bitsPerComponent) else { return nil }
            return Bitmap(image: image)
        }
    }
}

/// Published lock/busy values arrive before SwiftUI updates the representable. Release immediately,
/// even when a decoder callback happens to be ahead of that update in the main queue.
@MainActor final class ZoomDetailPrivacy {
    private var tokens: Set<AnyCancellable> = []

    init(_ model: Model, stop: @escaping () -> Void) {
        model.$hidden.sink { if $0 { stop() } }.store(in: &tokens)
        model.$accountBusy.sink { if $0 { stop() } }.store(in: &tokens)
    }
}
