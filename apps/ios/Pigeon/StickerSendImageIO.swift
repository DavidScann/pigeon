#if canImport(CoreGraphics) && canImport(ImageIO)
import Foundation
import CoreGraphics
import ImageIO

enum StickerSendImageIO {
    static func picture(_ url: URL) async -> StickerSend.Picture? {
        await Task.detached(priority: .userInitiated) { () -> StickerSend.Picture? in
            autoreleasepool {
                guard let source = CGImageSourceCreateWithURL(url as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
                      let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
                      let width = properties[kCGImagePropertyPixelWidth] as? NSNumber,
                      let height = properties[kCGImagePropertyPixelHeight] as? NSNumber else { return nil }
                let size = StickerSend.Picture(width: width.intValue, height: height.intValue)
                guard size.valid, pixels(source) != nil else { return nil }
                return size
            }
        }.value
    }

    /// ImageIO supplies oriented, bounded pixels. Rust writes the still WebP on every OS.
    /// Existing WebP (including animation) bypasses conversion in StickerSend.prepare.
    static func convert(_ source: URL, _ destination: URL) async throws {
        try Task.checkCancellation()
        let work = Task.detached(priority: .userInitiated) {
            try autoreleasepool {
                try Task.checkCancellation()
                guard let input = CGImageSourceCreateWithURL(source as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
                      let image = pixels(input), let raster = rgba(image) else {
                    throw StickerSend.Trouble(words: "This sticker can’t be converted to WebP.")
                }
                try Task.checkCancellation()
                guard let bytes = StickerPixels.webp(raster, width: image.width, height: image.height, premultiplied: true),
                      bytes.count <= StickerSend.mostBytes else {
                    throw StickerSend.Trouble(words: "This sticker can’t be converted to WebP.")
                }
                try Task.checkCancellation()
                try bytes.write(to: destination, options: .atomic)
            }
        }
        do {
            try await withTaskCancellationHandler(operation: {
                try await work.value
                try Task.checkCancellation()
            }, onCancel: { work.cancel() })
        } catch {
            // Wait for the worker before deleting, so a cancelled conversion cannot write late.
            try? FileManager.default.removeItem(at: destination)
            throw error
        }
    }

    private static func rgba(_ image: CGImage) -> [UInt8]? {
        guard let count = StickerPixels.byteCount(width: image.width, height: image.height),
              let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        var bytes = [UInt8](repeating: 0, count: count)
        let drawn = bytes.withUnsafeMutableBytes { buffer -> Bool in
            let layout = CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue
            guard let context = CGContext(data: buffer.baseAddress, width: image.width, height: image.height,
                bitsPerComponent: 8, bytesPerRow: image.width * 4, space: space, bitmapInfo: layout) else { return false }
            context.setBlendMode(.copy)
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            return true
        }
        return drawn ? bytes : nil
    }

    private static func pixels(_ source: CGImageSource) -> CGImage? {
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: StickerPixels.mostSide,
            kCGImageSourceShouldCache: false, kCGImageSourceShouldAllowFloat: false]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}
#endif
