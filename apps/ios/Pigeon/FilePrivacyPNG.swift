import Foundation

extension FilePrivacy {
    private static let crcTable: [UInt32] = (0..<256).map { number in
        var value = UInt32(number)
        for _ in 0..<8 { value = value & 1 == 0 ? value >> 1 : 0xedb88320 ^ (value >> 1) }
        return value
    }

    static func crc(_ d: Bytes, _ range: Range<Int>) -> UInt32 {
        var value: UInt32 = 0xffffffff
        for at in range { value = crcTable[Int((value ^ UInt32(d[at])) & 255)] ^ (value >> 8) }
        return value ^ 0xffffffff
    }

    static func pngChunk(_ name: String, _ payload: Data) -> Data {
        let body = Data(name.utf8) + payload
        return integer(payload.count) + body + integer(Int(crc(Bytes(body), 0..<body.count)))
    }

    static func png(_ d: Bytes) -> Data? {
        // Keep all known rendering/color, physical density and APNG control/data chunks byte for byte.
        let retained: Set<String> = ["IHDR", "PLTE", "IDAT", "tRNS", "cHRM", "gAMA", "iCCP", "sBIT", "sRGB",
                                     "cICP", "mDCv", "cLLi", "mDCV", "cLLI", "bKGD", "pHYs"]
        var at = 8, steps = 0, width = 0, height = 0, picture = false, exif = false
        var animation = 0, frames = 0, sequence = 0, frameData = false
        var out = Pieces(); out.keep(d, 0..<8)
        while at < d.count {
            steps += 1
            guard steps <= partLimit, !Task.isCancelled, d.count - at >= 12 else { return nil }
            let length = d.number(at, 4)
            guard length <= d.count - at - 12 else { return nil }
            let payload = at + 8, end = payload + length + 4, name = d.name(at + 4)
            guard (at + 4..<at + 8).allSatisfy({ (65...90).contains(d[$0]) || (97...122).contains(d[$0]) }),
                  Int(crc(d, at + 4..<end - 4)) == d.number(end - 4, 4) else { return nil }
            if at == 8 {
                guard name == "IHDR", length == 13 else { return nil }
                width = d.number(payload, 4); height = d.number(payload + 4, 4)
                guard width > 0, height > 0 else { return nil }
            } else if name == "IHDR" { return nil }
            switch name {
            case "IEND":
                guard picture, length == 0, end == d.count, animation == frames, frames == 0 || frameData else { return nil }
                out.keep(d, at..<end); return out.joined()
            case "eXIf":
                guard !exif, let metadata = tiff(d.slice(payload..<end - 4)) else { return nil }
                exif = true; out.add(pngChunk(name, metadata))
            case "tEXt", "zTXt", "iTXt":
                guard let zero = (payload..<end - 4).first(where: { d[$0] == 0 }), (1...79).contains(zero - payload) else { return nil }
                // XMP may contain rendering instructions outside the standard PNG/APNG data model.
                if d.has("XML:com.adobe.xmp", at: payload) { return nil }
            case "tIME":
                guard length == 7 else { return nil }
            case "acTL":
                guard animation == 0, !picture, length == 8 else { return nil }
                animation = d.number(payload, 4)
                guard animation > 0, animation <= partLimit else { return nil }
                out.keep(d, at..<end)
            case "fcTL":
                guard animation > 0, length == 26, frames == 0 || frameData, d.number(payload, 4) == sequence else { return nil }
                let w = d.number(payload + 4, 4), h = d.number(payload + 8, 4)
                guard w > 0, h > 0, w <= width, h <= height, d.number(payload + 12, 4) <= width - w,
                      d.number(payload + 16, 4) <= height - h, d[payload + 24] <= 2, d[payload + 25] <= 1 else { return nil }
                frames += 1; sequence += 1; frameData = false; out.keep(d, at..<end)
            case "fdAT":
                guard picture, frames > 0, length > 4, d.number(payload, 4) == sequence else { return nil }
                sequence += 1; frameData = true; out.keep(d, at..<end)
            default:
                // Unknown ancillary chunks may be extensions, signatures, or private data. Do not drop them.
                guard retained.contains(name) else { return nil }
                if name == "IDAT" { picture = true; if frames == 1 { frameData = true } }
                out.keep(d, at..<end)
            }
            at = end
        }
        return nil
    }
}
