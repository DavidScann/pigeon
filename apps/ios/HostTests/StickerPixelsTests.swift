import Foundation

@main enum StickerPixelsTests {
    static func main() throws {
        precondition(StickerPixels.mostSide == 480 && StickerPixels.mostBytes == 8 * 1024 * 1024)
        for bad in [Int.min, -1, 0, 481, Int.max] {
            precondition(StickerPixels.byteCount(width: bad, height: 1) == nil)
            precondition(StickerPixels.byteCount(width: 1, height: bad) == nil)
            precondition(StickerPixels.webp([0, 0, 0, 0], width: bad, height: 1) == nil)
        }
        precondition(StickerPixels.byteCount(width: 480, height: 480) == 480 * 480 * 4)
        for malformed: [UInt8] in [[], [0, 0, 0], [0, 0, 0, 0, 0]] {
            precondition(StickerPixels.webp(malformed, width: 1, height: 1) == nil)
        }
        precondition(StickerPixels.webp([200, 0, 0, 128], width: 1, height: 1, premultiplied: true) == nil)
        precondition(StickerPixels.webp([1, 0, 0, 0], width: 1, height: 1, premultiplied: true) == nil)
        precondition(pigeon_sticker_webp(nil, 4, 1, 1, false, nil, 32) == 0)

        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let straight: [UInt8] = [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 0, 0, 0, 0]
        let premultiplied: [UInt8] = [120, 60, 30, 128, 0, 64, 0, 64, 1, 0, 1, 1, 0, 0, 0, 0]
        try fixture(straight, width: 2, height: 2, name: "swift-straight", root: root)
        try fixture(premultiplied, width: 2, height: 2, premultiplied: true, name: "swift-premultiplied", root: root)
        var boundary: [UInt8] = []
        for y in 0..<480 {
            for x in 0..<480 {
                boundary += [UInt8((x * 37 + y * 17) & 255), UInt8((x * 19 + y * 43) & 255),
                             UInt8((x ^ y) & 255), x % 5 == 0 ? 128 : 255]
            }
        }
        try fixture(boundary, width: 480, height: 480, name: "swift-boundary", root: root)
        print("Sticker pixels: real Swift/C/Rust encoding, bounded dimensions and malformed RGBA passed")
    }

    private static func fixture(_ pixels: [UInt8], width: Int, height: Int, premultiplied: Bool = false, name: String, root: URL) throws {
        guard let bytes = StickerPixels.webp(pixels, width: width, height: height, premultiplied: premultiplied) else {
            preconditionFailure("actual native encoder failed: \(name)")
        }
        precondition(bytes.count > 20 && bytes.count <= StickerPixels.mostBytes)
        precondition(bytes.prefix(4) == Data("RIFF".utf8))
        precondition(bytes.dropFirst(8).prefix(8) == Data("WEBPVP8L".utf8))
        let riffLength = bytes.dropFirst(4).prefix(4).enumerated().reduce(0) { $0 | Int($1.element) << ($1.offset * 8) }
        precondition(riffLength + 8 == bytes.count)
        try bytes.write(to: root.appendingPathComponent(name + ".webp"))
    }
}
