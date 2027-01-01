import Foundation

/// The pixel-only C bridge accepts no paths and borrows the buffers only while encoding.
enum StickerPixels {
    static let mostSide = Int(PIGEON_STICKER_MAX_SIDE)
    static let mostBytes = Int(PIGEON_STICKER_MAX_WEBP_BYTES)

    static func byteCount(width: Int, height: Int) -> Int? {
        guard (1...mostSide).contains(width), (1...mostSide).contains(height) else { return nil }
        return width * height * 4
    }

    static func webp(_ rgba: [UInt8], width: Int, height: Int, premultiplied: Bool = false) -> Data? {
        guard let count = byteCount(width: width, height: height), rgba.count == count else { return nil }
        var output = [UInt8](repeating: 0, count: mostBytes)
        let written = rgba.withUnsafeBufferPointer { pixels in
            output.withUnsafeMutableBufferPointer { bytes in
                pigeon_sticker_webp(pixels.baseAddress, pixels.count, UInt32(width), UInt32(height),
                                    premultiplied, bytes.baseAddress, bytes.count)
            }
        }
        guard written > 0, written <= output.count else { return nil }
        return Data(output.prefix(written))
    }
}
