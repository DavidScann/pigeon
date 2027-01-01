import Foundation

extension FilePrivacy {
    static func jpeg(_ d: Bytes) -> Data? {
        var out = Pieces(), at = 2, steps = 0, frame = false, scan = false, exif = false
        var profileCount: Int?, profiles: Set<Int> = []
        out.keep(d, 0..<2)
        while at < d.count {
            steps += 1
            guard steps <= partLimit, !Task.isCancelled, d.count - at >= 2, d[at] == 0xff else { return nil }
            let marker = d[at + 1]
            if marker == 0xff { out.keep(d, at..<at + 1); at += 1; continue }
            if marker == 0xd9 {
                // MPF, motion photos, HDR gain maps and arbitrary trailers must never lose a second image.
                guard scan, at + 2 == d.count, profileCount == nil || profiles.count == profileCount else { return nil }
                out.keep(d, at..<at + 2)
                return out.joined()
            }
            guard d.count - at >= 4 else { return nil }
            let length = d.number(at + 2, 2)
            guard length >= 2, length <= d.count - at - 2 else { return nil }
            let payload = at + 4, end = at + 2 + length, count = length - 2
            switch marker {
            case 0xe0:
                if d.has("JFIF\0", at: payload) {
                    guard count >= 14, d[payload + 5] == 1, count == 14 + 3 * Int(d[payload + 12]) * Int(d[payload + 13]) else { return nil }
                    out.add(Data([0xff, 0xe0, 0, 16])); out.keep(d, payload..<payload + 12)
                    out.add(Data([0, 0])) // Remove the embedded JFIF thumbnail, retaining density.
                } else if !d.has("JFXX\0", at: payload) { return nil }
            case 0xe1:
                // XMP can describe HDR gain maps or panorama presentation. Keep the original with a warning.
                guard !exif, count >= 6, d.has("Exif\0\0", at: payload), let metadata = tiff(d.slice(payload + 6..<end)),
                      metadata.count <= 65_527 else { return nil }
                exif = true
                out.add(Data([0xff, 0xe1]) + integer(metadata.count + 8, bytes: 2) + Data("Exif\0\0".utf8) + metadata)
            case 0xe2:
                // MPF and any other APP2 extension are not ordinary color profiles.
                guard count >= 14, d.has("ICC_PROFILE\0", at: payload) else { return nil }
                let index = Int(d[payload + 12]), total = Int(d[payload + 13])
                guard index > 0, index <= total, profileCount == nil || profileCount == total, profiles.insert(index).inserted else { return nil }
                profileCount = total; out.keep(d, at..<end)
            case 0xee:
                guard count == 12, d.has("Adobe", at: payload) else { return nil }
                out.keep(d, at..<end)
            case 0xfe: break // A JPEG comment has no rendering role.
            case 0xc0, 0xc1, 0xc2:
                guard !frame, count >= 6, d.number(payload + 1, 2) > 0, d.number(payload + 3, 2) > 0,
                      count == 6 + 3 * Int(d[payload + 5]) else { return nil }
                frame = true; out.keep(d, at..<end)
            case 0xc4, 0xdb, 0xdd:
                out.keep(d, at..<end)
            case 0xda:
                guard frame, count >= 4, count == 4 + 2 * Int(d[payload]) else { return nil }
                scan = true; out.keep(d, at..<end)
                var next = end
                while d.count - next >= 2 {
                    if next % 65_536 == 0 && Task.isCancelled { return nil }
                    if d[next] != 0xff { next += 1; continue }
                    let code = d[next + 1]
                    if code == 0 || (0xd0...0xd7).contains(code) { next += 2 }
                    else if code == 0xff { next += 1 }
                    else { break }
                }
                guard d.count - next >= 2 else { return nil }
                out.keep(d, end..<next); at = next; continue
            default: return nil
            }
            at = end
        }
        return nil
    }
}
