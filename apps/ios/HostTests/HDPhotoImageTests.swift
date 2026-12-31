#if canImport(CoreGraphics) && canImport(ImageIO) && canImport(UniformTypeIdentifiers)
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

/// Synthetic Apple-framework checks. The runner runs these on macOS, without UIKit or an account.
@main enum HDPhotoImageTests {
    private struct Failure: Error {}
    private static func check(_ value: Bool, _ words: String) { precondition(value, words) }

    static func main() throws {
        try orientationsAndPrivacy()
        try detail()
        try transparency()
        try conservativeFormats()
        check(HDPhotoImageIO.prepare(nil) == nil, "an absent source has no output")
        let broken = CGImageSourceCreateWithData(Data([0, 1, 2, 3]) as CFData, nil)
        check(HDPhotoImageIO.prepare(broken) == nil, "invalid input has no output")
        print("HD photo ImageIO: all eight orientations, private metadata removal, larger still detail, JPEG/byte/dimension contract, white transparency and format/depth fallback passed")
    }

    private static func pixels(width: Int, height: Int, clear: Bool = false) throws -> CGImage {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { throw Failure() }
        context.clear(CGRect(x: 0, y: 0, width: width, height: height))
        let halfWidth = CGFloat(width) / 2, halfHeight = CGFloat(height) / 2
        let quadrants: [(CGFloat, CGFloat, [CGFloat])] = [(0, 0, [1, 0, 0, 1]), (halfWidth, 0, [0, 1, 0, 1]),
            (0, halfHeight, [0, 0, 1, 1]), (halfWidth, halfHeight, [1, 1, 0, 1])]
        for (x, y, color) in clear ? Array(quadrants.suffix(1)) : quadrants {
            guard let color = CGColor(colorSpace: space, components: color) else { throw Failure() }
            context.setFillColor(color)
            context.fill(CGRect(x: x, y: y, width: halfWidth, height: halfHeight))
        }
        guard let image = context.makeImage() else { throw Failure() }
        return image
    }

    private static func fixture(_ image: CGImage, type: UTType = .jpeg, orientation: Int = 1) throws -> Data {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data as CFMutableData, type.identifier as CFString, 1, nil) else { throw Failure() }
        let properties: [CFString: Any] = [kCGImageDestinationLossyCompressionQuality: 1.0, kCGImagePropertyOrientation: orientation,
            kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 12.3456, kCGImagePropertyGPSLatitudeRef: "N",
                kCGImagePropertyGPSLongitude: 78.9012, kCGImagePropertyGPSLongitudeRef: "E"],
            kCGImagePropertyTIFFDictionary: [kCGImagePropertyTIFFMake: "PRIVATE-device", kCGImagePropertyTIFFModel: "PRIVATE-model"],
            kCGImagePropertyExifDictionary: [kCGImagePropertyExifDateTimeOriginal: "2020:01:02 03:04:05",
                kCGImagePropertyExifUserComment: "PRIVATE-comment"]]
        CGImageDestinationAddImage(destination, image, properties as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { throw Failure() }
        return data as Data
    }

    private static func source(_ data: Data) throws -> CGImageSource {
        guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { throw Failure() }
        return source
    }

    private static func color(_ image: CGImage, x: Double, y: Double) throws -> [Int] {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { throw Failure() }
        context.interpolationQuality = .none
        let offsetX = Int(Double(image.width) * x)
        let offsetY = Int(Double(image.height) * y)
        context.draw(image, in: CGRect(x: -offsetX, y: -offsetY, width: image.width, height: image.height))
        guard let bytes = context.data?.assumingMemoryBound(to: UInt8.self) else { throw Failure() }
        return (0..<3).map { Int(bytes[$0]) }
    }

    private static func output(_ made: HDPhotoPreparation.Made<CGImage>) throws -> CGImage {
        check(!made.data.isEmpty && made.data.count <= HDPhotoPreparation.mostBytes, "encoded JPEG always fits the current byte budget")
        check(HDPhotoPreparation.fits(width: made.picture.width, height: made.picture.height, edge: HDPhotoPreparation.mostEdge), "actual output pixels fit the raster budget")
        let source = try source(made.data)
        check(CGImageSourceGetType(source) as String? == UTType.jpeg.identifier, "the file remains a JPEG")
        check(CGImageSourceGetCount(source) == 1, "one still is written")
        guard let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] else { throw Failure() }
        check(image.width == made.picture.width && image.height == made.picture.height, "OutFile dimensions describe the encoded upright pixels")
        check(properties[kCGImagePropertyGPSDictionary] == nil, "GPS/location is absent")
        check(!String(describing: properties).contains("PRIVATE") && !String(describing: properties).contains("2020:01:02"), "source camera, comment and capture date are absent")
        check((properties[kCGImagePropertyOrientation] as? NSNumber)?.intValue ?? 1 == 1, "JPEG needs no EXIF turn")
        return image
    }

    private static func orientationsAndPrivacy() throws {
        let image = try pixels(width: 80, height: 48)
        for orientation in 1...8 {
            let data = try fixture(image, orientation: orientation), source = try source(data)
            let before = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
            check(before?[kCGImagePropertyGPSDictionary] != nil && String(describing: before).contains("PRIVATE"), "the synthetic JPEG really contains private metadata")
            guard let made = HDPhotoImageIO.prepare(source),
                  let upright = CGImageSourceCreateThumbnailAtIndex(source, 0,
                    [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                     kCGImageSourceThumbnailMaxPixelSize: 80] as CFDictionary) else { throw Failure() }
            let written = try output(made)
            check(made.data != data, "even an already small JPEG is freshly encoded")
            check(written.width == (orientation >= 5 ? 48 : 80) && written.height == (orientation >= 5 ? 80 : 48), "all rotated/mirrored dimensions are upright")
            for (x, y) in [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)] {
                let expected = try color(upright, x: x, y: y), actual = try color(written, x: x, y: y)
                check(zip(expected, actual).allSatisfy { abs($0 - $1) < 25 }, "rotation and mirrored corner colors survive redraw and fresh JPEG encoding")
            }
        }
    }

    private static func detail() throws {
        try autoreleasepool {
            let data = try fixture(pixels(width: 5000, height: 3000)), source = try source(data)
            guard let made = HDPhotoImageIO.prepare(source) else { throw Failure() }
            let written = try output(made)
            check(written.width == 5000 && written.height == 3000, "an eligible 15 MP source retains detail above the former 4096 edge")
        }
        try autoreleasepool {
            let data = try fixture(pixels(width: 6000, height: 4000)), source = try source(data)
            guard let made = HDPhotoImageIO.prepare(source) else { throw Failure() }
            let written = try output(made)
            check(written.width > 4096 && written.width * written.height <= HDPhotoPreparation.mostPixels, "larger sources gain detail within the pixel budget")
        }
    }

    private static func transparency() throws {
        let source = try source(fixture(pixels(width: 80, height: 48, clear: true), type: .png))
        guard let made = HDPhotoImageIO.prepare(source) else { throw Failure() }
        let written = try output(made)
        let colors = try [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)].map { try color(written, x: $0.0, y: $0.1) }
        check(colors.filter { $0.allSatisfy { $0 > 235 } }.count == 3, "transparent areas become white for the JPEG contract")
    }

    private static func conservativeFormats() throws {
        let tiff = try source(fixture(pixels(width: 6000, height: 64), type: .tiff))
        guard let ordinary = HDPhotoImageIO.prepare(tiff) else { throw Failure() }
        check(try output(ordinary).width == 4096, "less common source formats retain the existing HD edge")
        let bytes = Data(repeating: 0x88, count: 6000 * 64 * 2)
        guard let provider = CGDataProvider(data: bytes as CFData),
              let image = CGImage(width: 6000, height: 64, bitsPerComponent: 16, bitsPerPixel: 16, bytesPerRow: 6000 * 2,
                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
                provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent) else { throw Failure() }
        let deep = try source(fixture(image, type: .png))
        let properties = CGImageSourceCopyPropertiesAtIndex(deep, 0, nil) as? [CFString: Any]
        check((properties?[kCGImagePropertyDepth] as? NSNumber)?.intValue == 16, "the PNG fixture really has sixteen-bit pixels")
        guard let made = HDPhotoImageIO.prepare(deep) else { throw Failure() }
        check(try output(made).width <= 2048 && made.picture.image.bitsPerComponent == 8, "high-depth input safely falls back to a small RGB8 JPEG")
    }
}
#endif
