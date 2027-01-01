// A synthetic ImageIO/CoreGraphics host for the unmodified production conversion body.
// It checks the draw/decode contract; actual Apple framework behavior needs its own SDK.
import Foundation

typealias CFString = String
typealias CFURL = URL
typealias CFDictionary = [String: Any]
let kCGImageSourceShouldCache = "cache"
let kCGImageSourceShouldAllowFloat = "float"
let kCGImagePropertyPixelWidth = "width"
let kCGImagePropertyPixelHeight = "height"
let kCGImageSourceCreateThumbnailFromImageAlways = "thumbnail"
let kCGImageSourceCreateThumbnailWithTransform = "orientation"
let kCGImageSourceThumbnailMaxPixelSize = "bound"

enum StickerSend {
    static let mostBytes = 8 * 1024 * 1024
    struct Trouble: Error { let words: String }
    struct Picture: Sendable {
        let width, height: Int
        var valid: Bool { (1...32_768).contains(width) && (1...32_768).contains(height) }
    }
}
func autoreleasepool<T>(invoking body: () throws -> T) rethrows -> T { try body() }

struct CGImage: Sendable { let width, height: Int; let rgba: [UInt8] }
struct CGImageSource { let image: CGImage; let block: Bool }

final class StickerPixelDrawGate: @unchecked Sendable {
    static let shared = StickerPixelDrawGate()
    let arrived = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0)
}
func CGImageSourceCreateWithURL(_ url: CFURL, _ options: CFDictionary?) -> CGImageSource? {
    precondition(options?[kCGImageSourceShouldCache] as? Bool == false)
    switch url.lastPathComponent {
    case "missing": return nil
    case "oversized": return CGImageSource(image: CGImage(width: 481, height: 1, rgba: []), block: false)
    case "zero": return CGImageSource(image: CGImage(width: 0, height: 1, rgba: []), block: false)
    default:
        return CGImageSource(image: CGImage(width: 2, height: 2, rgba: [120, 60, 30, 128, 0, 64, 0, 64,
            1, 0, 1, 1, 0, 0, 0, 0]), block: url.lastPathComponent == "blocked")
    }
}
func CGImageSourceCopyPropertiesAtIndex(_ source: CGImageSource, _ index: Int, _ options: CFDictionary?) -> Any? {
    [kCGImagePropertyPixelWidth: NSNumber(value: source.image.width), kCGImagePropertyPixelHeight: NSNumber(value: source.image.height)]
}
func CGImageSourceCreateThumbnailAtIndex(_ source: CGImageSource, _ index: Int, _ options: CFDictionary?) -> CGImage? {
    precondition(index == 0)
    precondition(options?[kCGImageSourceCreateThumbnailFromImageAlways] as? Bool == true)
    precondition(options?[kCGImageSourceCreateThumbnailWithTransform] as? Bool == true)
    precondition(options?[kCGImageSourceThumbnailMaxPixelSize] as? Int == 480)
    precondition(options?[kCGImageSourceShouldCache] as? Bool == false)
    precondition(options?[kCGImageSourceShouldAllowFloat] as? Bool == false)
    if source.block {
        StickerPixelDrawGate.shared.arrived.signal()
        precondition(StickerPixelDrawGate.shared.release.wait(timeout: .now() + 10) == .success)
    }
    return source.image
}

struct CGColorSpace {
    static let sRGB = "sRGB"
    init?(name: String) { precondition(name == Self.sRGB) }
}
struct CGBitmapInfo: OptionSet {
    let rawValue: UInt32
    static let byteOrder32Big = CGBitmapInfo(rawValue: 4 << 12)
}
enum CGImageAlphaInfo: UInt32 { case premultipliedLast = 1 }
final class CGContext {
    enum BlendMode { case copy }
    let data: UnsafeMutableRawPointer, width: Int, height: Int
    var copies = false
    init?(data: UnsafeMutableRawPointer?, width: Int, height: Int, bitsPerComponent: Int, bytesPerRow: Int, space: CGColorSpace, bitmapInfo: UInt32) {
        precondition(bitsPerComponent == 8 && bytesPerRow == width * 4)
        precondition(bitmapInfo == CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue)
        guard let data else { return nil }
        self.data = data; self.width = width; self.height = height
    }
    func setBlendMode(_ mode: BlendMode) { copies = true }
    func draw(_ image: CGImage, in rect: CGRect) {
        precondition(copies && image.width == width && image.height == height)
        precondition(rect == CGRect(x: 0, y: 0, width: width, height: height))
        image.rgba.withUnsafeBytes { bytes in data.copyMemory(from: bytes.baseAddress!, byteCount: bytes.count) }
    }
}
