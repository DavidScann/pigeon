#if canImport(CoreGraphics) && canImport(ImageIO) && canImport(UniformTypeIdentifiers)
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

/// ImageIO supplies upright pixels; only freshly drawn RGB8 pixels reach the JPEG destination.
/// Source EXIF/GPS/IPTC/XMP, auxiliary pictures and original encoded bytes are never copied.
enum HDPhotoImageIO {
    static func prepare(_ source: CGImageSource?) -> HDPhotoPreparation.Made<CGImage>? {
        guard let source, CGImageSourceGetCount(source) > 0 else { return nil }
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0,
            [kCGImageSourceShouldCache: false] as CFDictionary) as? [CFString: Any]
        func number(_ key: CFString) -> Int {
            guard let value = (properties?[key] as? NSNumber)?.doubleValue, let number = Int(exactly: value) else { return 0 }
            return number
        }
        let width = number(kCGImagePropertyPixelWidth), height = number(kCGImagePropertyPixelHeight)
        let type = CGImageSourceGetType(source) as String?
        let ordinary = [UTType.jpeg.identifier, UTType.png.identifier, UTType.heic.identifier, UTType.heif.identifier, UTType.webP.identifier]
        let depth = number(kCGImagePropertyDepth), orientation = number(kCGImagePropertyOrientation)
        let larger = CGImageSourceGetCount(source) == 1 && type.map { ordinary.contains($0) } == true
            && (1...8).contains(depth) && (orientation == 0 || (1...8).contains(orientation))
        return HDPhotoPreparation.prepare(width: width, height: height, larger: larger, decode: { edge in
            // High-bit-depth or unknown sources still convert, at standard dimensions to bound scratch memory.
            guard (1...8).contains(depth) || edge <= 2048 else { return nil }
            guard let image = pixels(source, edge: edge) else { return nil }
            return HDPhotoPreparation.Picture(image: image, width: image.width, height: image.height)
        }, encode: jpeg)
    }

    private static func pixels(_ source: CGImageSource, edge: Int) -> CGImage? {
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: edge,
            kCGImageSourceShouldCache: false, kCGImageSourceShouldCacheImmediately: true, kCGImageSourceShouldAllowFloat: false]
        guard let decoded = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
              HDPhotoPreparation.fits(width: decoded.width, height: decoded.height, edge: edge),
              decoded.bitsPerComponent <= 16, decoded.bitsPerPixel <= 64,
              decoded.bitsPerComponent <= 8 || edge <= 2048, let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: decoded.width, height: decoded.height, bitsPerComponent: 8,
                bytesPerRow: decoded.width * 4, space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        let rect = CGRect(x: 0, y: 0, width: decoded.width, height: decoded.height)
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(rect)
        context.interpolationQuality = .high
        context.draw(decoded, in: rect)
        return context.makeImage()
    }

    private static func jpeg(_ image: CGImage, quality: Double) -> Data? {
        autoreleasepool {
            let data = NSMutableData()
            guard let destination = CGImageDestinationCreateWithData(data as CFMutableData, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
            CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
            guard CGImageDestinationFinalize(destination) else { return nil }
            return data as Data
        }
    }
}
#endif
