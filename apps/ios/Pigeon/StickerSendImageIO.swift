#if canImport(CoreGraphics) && canImport(ImageIO) && canImport(UniformTypeIdentifiers)
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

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

    /// Some systems decode WebP but cannot encode it. Keep the sticker unsent on those systems.
    static func convert(_ source: URL, _ destination: URL) async throws {
        let made = await Task.detached(priority: .userInitiated) {
            autoreleasepool { () -> Bool in
                guard (CGImageDestinationCopyTypeIdentifiers() as? [String])?.contains(UTType.webP.identifier) == true,
                      let input = CGImageSourceCreateWithURL(source as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
                      let image = pixels(input) else { return false }
                let bytes = NSMutableData()
                guard let output = CGImageDestinationCreateWithData(bytes as CFMutableData, UTType.webP.identifier as CFString, 1, nil) else { return false }
                CGImageDestinationAddImage(output, image, [kCGImageDestinationLossyCompressionQuality: 1.0] as CFDictionary)
                guard CGImageDestinationFinalize(output), bytes.length > 0, bytes.length <= StickerSend.mostBytes else { return false }
                return (try? (bytes as Data).write(to: destination, options: .atomic)) != nil
            }
        }.value
        guard made else { throw StickerSend.Trouble(words: "This device can’t convert this sticker to WebP.") }
    }

    private static func pixels(_ source: CGImageSource) -> CGImage? {
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: 480,
            kCGImageSourceShouldCache: false, kCGImageSourceShouldAllowFloat: false]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}
#endif
