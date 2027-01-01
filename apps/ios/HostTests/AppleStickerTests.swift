import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

enum Kind { case voice, sticker, gif, image, video, document }

@main enum AppleStickerTests {
    private struct Failed: Error {}
    private static func bitmap(_ width: Int, _ height: Int) throws -> CGContext {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                      space: space, bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue)
        else { throw Failed() }
        return context
    }

    static func main() async throws {
        let work = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let source = work.appendingPathComponent("sample.png"), webp = work.appendingPathComponent("sample.webp")
        let input = try bitmap(960, 480)
        input.clear(CGRect(x: 0, y: 0, width: 960, height: 480))
        input.setFillColor(red: 1, green: 0, blue: 0, alpha: 0.5)
        input.fill(CGRect(x: 320, y: 0, width: 320, height: 480))
        input.setFillColor(red: 0, green: 1, blue: 0, alpha: 1)
        input.fill(CGRect(x: 640, y: 0, width: 320, height: 480))
        guard let image = input.makeImage(),
              let target = CGImageDestinationCreateWithURL(source as CFURL, UTType.png.identifier as CFString, 1, nil) else { throw Failed() }
        CGImageDestinationAddImage(target, image, nil)
        guard CGImageDestinationFinalize(target) else { throw Failed() }
        try await StickerSendImageIO.convert(source, webp)
        guard StickerSend.isWebP(webp), let dimensions = await StickerSendImageIO.picture(webp),
              dimensions.width == 480, dimensions.height == 240,
              let reader = CGImageSourceCreateWithURL(webp as CFURL, nil),
              let decoded = CGImageSourceCreateImageAtIndex(reader, 0, nil) else { throw Failed() }
        let output = try bitmap(480, 240)
        output.setBlendMode(.copy)
        output.draw(decoded, in: CGRect(x: 0, y: 0, width: 480, height: 240))
        guard let pixels = output.data?.assumingMemoryBound(to: UInt8.self) else { throw Failed() }
        func channel(_ x: Int, _ component: Int) -> Int { Int(pixels[(120 * 480 + x) * 4 + component]) }
        precondition(channel(80, 3) == 0)
        precondition(abs(channel(240, 0) - 128) <= 2 && abs(channel(240, 3) - 128) <= 2)
        precondition(channel(400, 1) >= 253 && channel(400, 3) == 255)
        print("Apple sticker ImageIO passed bounded PNG to lossless WebP with transparent and semitransparent pixels")
    }
}
