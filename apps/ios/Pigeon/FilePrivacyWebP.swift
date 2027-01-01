import Foundation

extension FilePrivacy {
    static func webp(_ d: Bytes) -> Data? {
        guard d.count >= 12, d.number(4, 4, little: true) == d.count - 8 else { return nil }
        var at = 12, steps = 0, flags = 0, width = 0, height = 0, extended = false, exif = false, profile = false
        var still = false, animation = false, frames = 0, alpha = false, out = Pieces()
        out.keep(d, 0..<12)
        while at < d.count {
            steps += 1
            guard steps <= partLimit, !Task.isCancelled, d.count - at >= 8 else { return nil }
            let name = d.name(at), length = d.number(at + 4, 4, little: true)
            guard length <= d.count - at - 8, length + length % 2 <= d.count - at - 8 else { return nil }
            let payload = at + 8, end = payload + length + length % 2
            switch name {
            case "VP8X":
                guard at == 12, length == 10, d[payload] & 0xc1 == 0, d.number(payload + 1, 3) == 0 else { return nil }
                extended = true; flags = Int(d[payload])
                width = d.number(payload + 4, 3, little: true) + 1; height = d.number(payload + 7, 3, little: true) + 1
                // XMP can describe HDR or another presentation that cannot safely be flattened here.
                guard flags & 4 == 0 else { return nil }
                out.keep(d, at..<end)
            case "ICCP":
                guard extended, !profile, !still, frames == 0 else { return nil }
                profile = true; out.keep(d, at..<end)
            case "ANIM":
                guard extended, flags & 2 != 0, !animation, !still, frames == 0, length == 6 else { return nil }
                animation = true; out.keep(d, at..<end)
            case "ANMF":
                guard animation, !still, length >= 16, d[payload + 15] & 0xfc == 0 else { return nil }
                let w = d.number(payload + 6, 3, little: true) + 1, h = d.number(payload + 9, 3, little: true) + 1
                guard w <= width, h <= height, d.number(payload, 3, little: true) * 2 <= width - w,
                      d.number(payload + 3, 3, little: true) * 2 <= height - h, webpFrame(d, payload + 16..<payload + length) else { return nil }
                frames += 1; out.keep(d, at..<end)
            case "ALPH":
                guard extended, flags & 2 == 0, flags & 16 != 0, !alpha, !still, length > 0 else { return nil }
                alpha = true; out.keep(d, at..<end)
            case "VP8 ", "VP8L":
                guard !still, !animation, length > 0, !(name == "VP8L" && alpha) else { return nil }
                still = true; out.keep(d, at..<end)
            case "EXIF":
                guard extended, !exif, flags & 8 != 0, still || frames > 0 else { return nil }
                let prefix = length >= 6 && d.has("Exif\0\0", at: payload) ? 6 : 0
                guard let metadata = tiff(d.slice(payload + prefix..<payload + length)) else { return nil }
                let body = (prefix == 6 ? Data("Exif\0\0".utf8) : Data()) + metadata
                out.add(Data("EXIF".utf8) + integer(body.count, little: true) + body + Data(repeating: 0, count: body.count % 2))
                exif = true
            default: return nil
            }
            at = end
        }
        guard still || frames > 0, !extended || ((flags & 8 != 0) == exif && (flags & 32 != 0) == profile && (flags & 2 != 0) == animation),
              !animation || frames > 0 else { return nil }
        var made = out.joined()
        made.replaceSubrange(4..<8, with: integer(made.count - 8, little: true))
        return made
    }

    private static func webpFrame(_ d: Bytes, _ range: Range<Int>) -> Bool {
        var at = range.lowerBound, picture = false, alpha = false, steps = 0
        while at < range.upperBound {
            steps += 1
            guard steps <= partLimit, range.upperBound - at >= 8 else { return false }
            let name = d.name(at), length = d.number(at + 4, 4, little: true)
            guard length > 0, length + length % 2 <= range.upperBound - at - 8 else { return false }
            if name == "ALPH" { guard !alpha, !picture else { return false }; alpha = true }
            else if name == "VP8 " || name == "VP8L" { guard !picture, !(alpha && name == "VP8L") else { return false }; picture = true }
            else { return false }
            at += 8 + length + length % 2
        }
        return picture
    }
}
