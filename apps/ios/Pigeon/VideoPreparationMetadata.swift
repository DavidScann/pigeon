import Foundation

/// Scrubs only a newly exported, nonfragmented MP4. Never copies an input container.
/// Box sizes and media offsets stay fixed; discarded metadata becomes zero-filled free space.
enum VideoPreparationMetadata {
    private static let maxHeader = 8_000_000, maxBoxes = 10_000
    private struct Box { let start: Int, body: Int, end: Int; let name: String }
    private struct Invalid: Error {}

    static func clean(_ file: URL, most: Int) throws -> Bool {
        let handle = try FileHandle(forUpdating: file)
        defer { try? handle.close() }
        let length = try handle.seekToEnd()
        guard most > 0, length > 0, length <= UInt64(most), length <= UInt64(Int.max) else { return false }
        func read(_ at: Int, _ count: Int) throws -> Data {
            try handle.seek(toOffset: UInt64(at))
            guard let data = try handle.read(upToCount: count), data.count == count else { throw Invalid() }
            return data
        }
        var at = 0, count = 0, movie: Box?, media: [Range<Int>] = [], blank: [Box] = []
        while at < Int(length) {
            count += 1
            guard count <= maxBoxes, Int(length) - at >= 8 else { return false }
            let head = try read(at, min(16, Int(length) - at))
            guard let box = box(head, at: 0, end: Int(length) - at, base: at) else { return false }
            if at == 0 {
                guard box.name == "ftyp", box.end - box.body >= 8, box.end - box.body <= 256,
                      (box.end - box.body) % 4 == 0 else { return false }
                let brands = try read(box.body, box.end - box.body)
                let known = ["isom", "iso2", "iso3", "iso4", "iso5", "iso6", "mp41", "mp42", "avc1", "M4V ", "qt  "]
                for offset in stride(from: 0, to: brands.count, by: 4) where offset != 4 {
                    guard known.contains(word(brands, offset)) else { return false }
                }
            } else {
                switch box.name {
                case "moov":
                    guard movie == nil, box.end - box.body <= maxHeader else { return false }
                    movie = box
                case "mdat":
                    guard box.end > box.body else { return false }
                    media.append(box.body..<box.end)
                case "free", "skip", "wide", "uuid", "meta", "udta": blank.append(box)
                default: return false // Fragmented, compressed or unfamiliar output is never sent.
                }
            }
            at = box.end
        }
        guard let movie, !media.isEmpty else { return false }
        let raw = try read(movie.body, movie.end - movie.body)
        guard let clean = cleanedMovie(raw, media: media) else { return false }
        // All parsing succeeds before anything is changed. At most the moov (8 MB) is in memory.
        try handle.seek(toOffset: UInt64(movie.body))
        try handle.write(contentsOf: clean)
        let zeros = Data(repeating: 0, count: 65_536)
        for box in blank {
            try handle.seek(toOffset: UInt64(box.start + 4))
            try handle.write(contentsOf: Data("free".utf8))
            try handle.seek(toOffset: UInt64(box.body))
            var remaining = box.end - box.body
            while remaining > 0 {
                let size = min(remaining, zeros.count)
                try handle.write(contentsOf: zeros.prefix(size))
                remaining -= size
            }
        }
        try handle.synchronize()
        return true
    }

    /// Codec configuration is playback data. Accept only bounded 8-bit 4:2:0 AVC configurations.
    static func ordinaryAVC(_ data: Data) -> Bool {
        guard data.count >= 7, data.count <= 65_536, data[0] == 1,
              [66, 77, 100].contains(Int(data[1])), data[3] > 0, data[3] <= 41,
              data[4] & 3 != 2 else { return false }
        var at = 6
        func nals(_ count: Int, _ kind: UInt8) -> Bool {
            guard count > 0 else { return false }
            for _ in 0..<count {
                guard at <= data.count - 2 else { return false }
                let length = Int(data[at]) * 256 + Int(data[at + 1])
                at += 2
                guard length > 0, length <= data.count - at, data[at] & 31 == kind else { return false }
                at += length
            }
            return true
        }
        guard nals(Int(data[5] & 31), 7), at < data.count else { return false }
        let count = Int(data[at]); at += 1
        guard nals(count, 8) else { return false }
        if at == data.count { return true }
        guard data[1] == 100, data.count - at >= 4, data[at] & 3 == 1,
              data[at + 1] & 7 == 0, data[at + 2] & 7 == 0 else { return false }
        let extensions = Int(data[at + 3]); at += 4
        return (extensions == 0 || nals(extensions, 13)) && at == data.count
    }

    private static func cleanedMovie(_ raw: Data, media: [Range<Int>]) -> Data? {
        var parser = Movie(data: raw, media: media)
        guard parser.walk(0..<raw.count, kind: "moov"), parser.videos == 1, parser.audios <= 1 else { return nil }
        return parser.data
    }

    private struct Movie {
        var data: Data
        let media: [Range<Int>]
        var count = 0, videos = 0, audios = 0

        mutating func children(_ range: Range<Int>) -> [Box]? {
            var at = range.lowerBound, found: [Box] = []
            while at < range.upperBound {
                count += 1
                guard count <= maxBoxes, let box = VideoPreparationMetadata.box(data, at: at, end: range.upperBound) else { return nil }
                found.append(box)
                at = box.end
            }
            return found
        }

        mutating func blank(_ box: Box) {
            data.replaceSubrange(box.start + 4..<box.start + 8, with: "free".utf8)
            zero(box.body..<box.end)
        }

        mutating func zero(_ range: Range<Int>) { data.resetBytes(in: range) }

        mutating func walk(_ range: Range<Int>, kind: String) -> Bool {
            guard let found = children(range) else { return false }
            let required: Set<String>
            let kept: Set<String>
            switch kind {
            case "moov": required = ["mvhd", "trak"]; kept = required
            case "trak": required = ["tkhd", "mdia"]; kept = required.union(["edts", "tapt"])
            case "mdia": required = ["mdhd", "hdlr", "minf"]; kept = required
            case "minf": required = ["dinf", "stbl"]; kept = required.union(["vmhd", "smhd"])
            case "dinf": required = ["dref"]; kept = required
            case "edts": required = ["elst"]; kept = required
            case "tapt": required = []; kept = ["clef", "prof", "enof"]
            case "stbl":
                required = ["stsd", "stts", "stsc", "stsz"]
                kept = required.union(["stz2", "ctts", "cslg", "stco", "co64", "stss", "stps", "sdtp", "sgpd", "sbgp"])
            default: return false
            }
            guard required.allSatisfy({ name in found.contains { $0.name == name } }) else { return false }
            for name in kept where name != "trak" {
                guard found.filter({ $0.name == name }).count <= 1 else { return false }
            }
            if kind == "trak" {
                guard let mdia = found.first(where: { $0.name == "mdia" }), let parts = children(mdia.body..<mdia.end),
                      let handler = parts.first(where: { $0.name == "hdlr" }), handler.end - handler.body >= 24 else { return false }
                switch word(data, handler.body + 8) {
                case "vide": videos += 1
                case "soun": audios += 1
                default: return false // Includes timed location, timecode, text and auxiliary tracks.
                }
                guard videos <= 1, audios <= 1 else { return false }
            }
            if kind == "stbl", !found.contains(where: { $0.name == "stco" || $0.name == "co64" }) { return false }
            for box in found {
                guard kept.contains(box.name) else {
                    if ["cmov", "rmra", "sinf", "senc", "pssh"].contains(box.name) { return false }
                    blank(box)
                    continue
                }
                switch box.name {
                case "trak", "mdia", "minf", "dinf", "edts", "tapt", "stbl":
                    guard walk(box.body..<box.end, kind: box.name) else { return false }
                case "mvhd", "tkhd", "mdhd":
                    let size = box.end - box.body
                    guard size >= 4, data[box.body] <= 1 else { return false }
                    let times = data[box.body] == 1 ? 16 : 8
                    let minimum = box.name == "mvhd" ? 100 : box.name == "tkhd" ? 84 : 24
                    guard size >= minimum + (times == 16 ? 12 : 0) else { return false }
                    zero(box.body + 4..<box.body + 4 + times)
                case "hdlr":
                    guard box.end - box.body >= 24 else { return false }
                    zero(box.body + 4..<box.body + 8)
                    zero(box.body + 12..<box.end) // Reserved fields and the untrusted handler/device name.
                case "dref":
                    guard box.end - box.body >= 8, number(data, box.body, 4) == 0,
                          number(data, box.body + 4, 4) == 1, let refs = children(box.body + 8..<box.end),
                          refs.count == 1, let ref = refs.first, ref.name == "url ", ref.end - ref.body == 4,
                          number(data, ref.body, 4) == 1 else { return false } // Self-contained only.
                case "stsd": guard descriptions(box) else { return false }
                case "stco", "co64":
                    let each = box.name == "co64" ? 8 : 4
                    guard box.end - box.body >= 8 else { return false }
                    let entries = number(data, box.body + 4, 4)
                    guard entries <= UInt64((box.end - box.body - 8) / each),
                          Int(entries) * each == box.end - box.body - 8 else { return false }
                    for at in stride(from: box.body + 8, to: box.end, by: each) {
                        let offset = number(data, at, each)
                        guard offset <= UInt64(Int.max), media.contains(where: { $0.contains(Int(offset)) }) else { return false }
                    }
                default: break // Fixed playback headers, sample timing and indexing tables.
                }
            }
            return true
        }

        mutating func descriptions(_ box: Box) -> Bool {
            guard box.end - box.body >= 8, number(data, box.body, 4) == 0,
                  number(data, box.body + 4, 4) == 1, let entries = children(box.body + 8..<box.end),
                  entries.count == 1, let entry = entries.first, entry.end - entry.body >= 8,
                  number(data, entry.body + 6, 2) == 1 else { return false }
            let start: Int, wanted: String
            switch entry.name {
            case "avc1", "avc3":
                guard entry.end - entry.body >= 78 else { return false }
                zero(entry.body..<entry.body + 6)
                zero(entry.body + 8..<entry.body + 24)
                zero(entry.body + 42..<entry.body + 74) // Compressor/camera name.
                start = entry.body + 78; wanted = "avcC"
            case "mp4a":
                guard entry.end - entry.body >= 28 else { return false }
                let version = number(data, entry.body + 8, 2)
                guard version <= 1 else { return false }
                start = entry.body + (version == 1 ? 44 : 28); wanted = "esds"
                guard start <= entry.end else { return false }
                zero(entry.body..<entry.body + 6)
                zero(entry.body + 10..<entry.body + 16)
            default: return false
            }
            guard let extensions = children(start..<entry.end), extensions.filter({ $0.name == wanted }).count == 1 else { return false }
            for item in extensions {
                let size = item.end - item.body
                switch item.name {
                case "avcC": guard ordinaryAVC(data.subdata(in: item.body..<item.end)) else { return false }
                case "esds": guard audioDescriptor(item) else { return false }
                case "pasp": guard size == 8 else { return false }
                case "clap": guard size == 32 else { return false }
                case "fiel": guard size == 2 else { return false }
                case "btrt": guard size == 12 else { return false }
                case "colr":
                    guard size >= 4 else { return false }
                    let name = word(data, item.body)
                    guard name == "nclc" && size == 10 || name == "nclx" && size == 11 else { return false }
                case "chan": guard size >= 16, size <= 64 else { return false }
                case "sinf": return false
                default: blank(item)
                }
            }
            return true
        }

        /// AAC descriptors may contain an optional URL. Accept the ordinary, URL-free form only.
        func audioDescriptor(_ box: Box) -> Bool {
            guard box.end - box.body >= 4, number(data, box.body, 4) == 0 else { return false }
            func descriptor(_ at: inout Int, end: Int, tag: UInt8) -> Range<Int>? {
                guard at < end, data[at] == tag else { return nil }
                at += 1
                var length = 0
                for _ in 0..<4 {
                    guard at < end else { return nil }
                    let byte = data[at]; at += 1
                    length = length * 128 + Int(byte & 127)
                    if byte & 128 == 0 {
                        guard length <= end - at else { return nil }
                        let range = at..<at + length
                        at += length
                        return range
                    }
                }
                return nil
            }
            var at = box.body + 4
            guard let es = descriptor(&at, end: box.end, tag: 3), at == box.end, es.count >= 3, data[es.lowerBound + 2] == 0 else { return false }
            at = es.lowerBound + 3
            guard let decoder = descriptor(&at, end: es.upperBound, tag: 4), decoder.count >= 13,
                  data[decoder.lowerBound] == 0x40, data[decoder.lowerBound + 1] >> 2 == 5 else { return false }
            var configAt = decoder.lowerBound + 13
            guard let config = descriptor(&configAt, end: decoder.upperBound, tag: 5),
                  configAt == decoder.upperBound, config.count >= 2, config.count <= 64,
                  data[config.lowerBound] >> 3 == 2 else { return false } // AAC-LC.
            guard let sl = descriptor(&at, end: es.upperBound, tag: 6), sl.count == 1, data[sl.lowerBound] == 2,
                  at == es.upperBound else { return false }
            return true
        }
    }

    private static func box(_ data: Data, at: Int, end: Int, base: Int = 0) -> Box? {
        guard at >= 0, at <= data.count - 8, end - at >= 8 else { return nil }
        let short = number(data, at, 4)
        let head = short == 1 ? 16 : 8
        guard at <= data.count - head, end - at >= head else { return nil }
        let size = short == 0 ? UInt64(end - at) : short == 1 ? number(data, at + 8, 8) : short
        guard size >= UInt64(head), size <= UInt64(end - at) else { return nil }
        return Box(start: base + at, body: base + at + head, end: base + at + Int(size), name: word(data, at + 4))
    }

    private static func word(_ data: Data, _ at: Int) -> String {
        String(bytes: data[at..<at + 4], encoding: .isoLatin1) ?? ""
    }

    private static func number(_ data: Data, _ at: Int, _ count: Int) -> UInt64 {
        data[at..<at + count].reduce(0) { $0 << 8 | UInt64($1) }
    }
}
