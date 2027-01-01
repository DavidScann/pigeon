import Foundation

@main enum FilePrivacyTests {
    static func check(_ condition: Bool, _ message: String) { precondition(condition, message) }
    static func integer(_ number: Int, _ bytes: Int = 4, little: Bool = false) -> Data {
        Data((0..<bytes).map { UInt8(truncatingIfNeeded: number >> (8 * (little ? $0 : bytes - $0 - 1))) })
    }
    static let secret = Data("PRIVATE-camera-location".utf8)
    static func tiff(_ turn: Int, little: Bool = false) -> Data {
        var d = Data(little ? [73, 73, 42, 0, 8, 0, 0, 0] : [77, 77, 0, 42, 0, 0, 0, 8])
        d.append(integer(2, 2, little: little))
        for (tag, type, count, value) in [(0x112, 3, 1, turn), (0x10f, 2, secret.count + 1, 38)] {
            d.append(integer(tag, 2, little: little)); d.append(integer(type, 2, little: little))
            d.append(integer(count, little: little)); d.append(integer(value, type == 3 ? 2 : 4, little: little))
            if type == 3 { d.append(Data([0, 0])) }
        }
        d.append(Data(repeating: 0, count: 4)); d.append(secret); d.append(0)
        return d
    }
    static func segment(_ marker: UInt8, _ payload: Data) -> Data { Data([0xff, marker]) + integer(payload.count + 2, 2) + payload }
    static let frame = segment(0xc0, Data([8, 0, 2, 0, 3, 1, 1, 0x11, 0]))
    static let scan = segment(0xda, Data([1, 1, 0, 0, 63, 0])) + Data([1, 2, 0xff, 0, 3, 0xff, 0xd0, 4, 0xff, 0xd9])
    static func jpeg(_ turn: Int = 1, little: Bool = false) -> Data {
        Data([0xff, 0xd8]) + segment(0xe1, Data([69, 120, 105, 102, 0, 0]) + tiff(turn, little: little)) + segment(0xfe, secret) + frame + scan
    }
    static let pngHead = Data([137, 80, 78, 71, 13, 10, 26, 10])
    static let ihdr = FilePrivacy.pngChunk("IHDR", integer(3) + integer(2) + Data([8, 6, 0, 0, 0]))
    static let idat = FilePrivacy.pngChunk("IDAT", Data([1, 2, 3]))
    static let iend = FilePrivacy.pngChunk("IEND", Data())
    static func png(_ turn: Int = 1) -> Data {
        pngHead + ihdr + FilePrivacy.pngChunk("eXIf", tiff(turn))
            + FilePrivacy.pngChunk("tEXt", Data([65, 117, 116, 104, 111, 114, 0]) + secret) + idat + iend
    }
    static func webpChunk(_ name: String, _ payload: Data) -> Data {
        Data(name.utf8) + integer(payload.count, little: true) + payload + Data(repeating: 0, count: payload.count % 2)
    }
    static func riff(_ chunks: Data) -> Data { Data("RIFF".utf8) + integer(chunks.count + 4, little: true) + Data("WEBP".utf8) + chunks }
    static func webp(_ turn: Int = 1, animated: Bool = false, unknown: Bool = false) -> Data {
        let header = webpChunk("VP8X", Data([animated ? 10 : 8, 0, 0, 0, 2, 0, 0, 1, 0, 0]))
        let picture = webpChunk("VP8L", Data([47, 0, 1, 2, 3]))
        let extras = unknown ? webpChunk("PRIV", secret) : Data()
        let frame = webpChunk("ANMF", Data([0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 0, 0, 90, 0, 0, 0]) + picture + extras)
        let content = animated ? webpChunk("ANIM", Data([0, 0, 0, 0, 3, 0])) + frame + frame : picture + extras
        return riff(header + content + webpChunk("EXIF", tiff(turn)))
    }

    @MainActor static func main() async throws {
        if CommandLine.arguments.count == 3 {
            let source = URL(fileURLWithPath: CommandLine.arguments[1]), target = URL(fileURLWithPath: CommandLine.arguments[2])
            try FileManager.default.copyItem(at: source, to: target)
            let clean = try await FilePrivacy.clean(target, most: Maker.sealedMost)
            print(clean ? "cleaned" : "original"); return
        }
        try containers()
        fuzz()
        try await files()
        try await maker()
        print("File privacy: container, malformed input, bounds, cancellation and production Maker.file checks passed")
    }

    static func containers() throws {
        for little in [false, true] {
            for turn in 1...8 {
                let metadata = tiff(turn, little: little), minimal = FilePrivacy.tiff(metadata)!
                let bytes = FilePrivacy.Bytes(minimal)
                check(bytes.number(8, 2, little: little) == 1, "only the orientation remains in this TIFF fixture")
                check(bytes.number(18, 2, little: little) == turn, "orientation/mirroring survives both TIFF byte orders")
                check(minimal.range(of: secret) == nil, "camera data removed")
                for original in [jpeg(turn, little: little), png(turn), webp(turn), webp(turn, animated: true)] {
                    guard let clean = FilePrivacy.cleaned(original) else { preconditionFailure("recognized container refused") }
                    check(clean.count <= original.count && clean.range(of: secret) == nil, "metadata removed without growing the attachment")
                    check(FilePrivacy.cleaned(clean) == clean, "cleaning is idempotent")
                }
            }
        }
        let cleanJPEG = FilePrivacy.cleaned(jpeg())!
        check(cleanJPEG.suffix(frame.count + scan.count) == frame + scan, "JPEG frame/scans and stuffed/restart bytes are unchanged")
        let jfif = segment(0xe0, Data([74, 70, 73, 70, 0, 1, 2, 1, 0, 72, 0, 72, 1, 1, 10, 20, 30]))
        let thumb = Data([0xff, 0xd8]) + jfif + frame + scan
        check(FilePrivacy.cleaned(thumb)!.count == thumb.count - 3, "JFIF thumbnail removed without removing density")
        for unsupported in [segment(0xe1, Data("http://ns.adobe.com/xap/1.0/".utf8)), segment(0xe2, Data("MPF-extra-images".utf8)),
                            segment(0xeb, Data("JUMBF-HDR".utf8)), segment(0xed, Data("Photoshop".utf8))] {
            check(FilePrivacy.cleaned(Data([0xff, 0xd8]) + unsupported + frame + scan) == nil, "unfamiliar JPEG rendering extensions retain the original")
        }
        check(FilePrivacy.cleaned(jpeg() + Data("motion-video".utf8)) == nil, "trailing movie/image data cannot be silently truncated")
        check(FilePrivacy.cleaned(Data([0xff, 0xd8]) + segment(0xe1, Data([69, 120, 105, 102, 0, 0]) + tiff(9)) + frame + scan) == nil, "invalid orientation is not normalized")
        let duplicated = Data([0xff, 0xd8]) + segment(0xe1, Data([69, 120, 105, 102, 0, 0]) + tiff(1))
            + segment(0xe1, Data([69, 120, 105, 102, 0, 0]) + tiff(6)) + frame + scan
        check(FilePrivacy.cleaned(duplicated) == nil, "conflicting EXIF blocks keep their original")
        for original in [jpeg(), png(), webp(), webp(animated: true)] {
            for end in 0..<original.count { check(FilePrivacy.cleaned(Data(original.prefix(end))) == nil, "every truncated prefix fails safely") }
        }
        var badCRC = png(); badCRC[30] ^= 1
        check(FilePrivacy.cleaned(badCRC) == nil, "bad PNG CRC keeps original")
        for name in ["vpAg", "dSIG", "sTER", "XXXX"] {
            check(FilePrivacy.cleaned(pngHead + ihdr + FilePrivacy.pngChunk(name, secret) + idat + iend) == nil, "unknown PNG chunks are not discarded")
        }
        check(FilePrivacy.cleaned(png() + secret) == nil, "PNG trailer kept as part of original")
        check(FilePrivacy.cleaned(webp(6, animated: true, unknown: true)) == nil, "unknown WebP frame subchunks preserve the entire animation")
        check(FilePrivacy.cleaned(webp() + secret) == nil, "WebP RIFF extent must match exactly")
        let original = png()
        let wrapped = Data([11, 22, 33]) + original
        check(FilePrivacy.cleaned(wrapped.dropFirst(3)) == FilePrivacy.cleaned(original), "Data slices with nonzero indices work")
        let many = pngHead + ihdr + (0..<FilePrivacy.partLimit).reduce(into: Data()) { data, _ in data.append(FilePrivacy.pngChunk("tEXt", Data([65, 0]))) } + idat + iend
        check(FilePrivacy.cleaned(many) == nil, "part count bounds hostile containers")
        check(FilePrivacy.cleaned(Data(repeating: 0, count: FilePrivacy.inspectionLimit + 1)) == nil, "inspection memory is bounded")
        for data in [Data("GIF89a PRIVATE".utf8), Data("%PDF-1.7 PRIVATE".utf8), Data("PK PRIVATE document".utf8),
                     Data([0, 0, 0, 24]) + Data("ftypheic PRIVATE".utf8), Data([0, 0, 0, 24]) + Data("ftypmp42 PRIVATE".utf8)] {
            check(FilePrivacy.cleaned(data) == nil, "general files, GIF, HEIC and movie containers are not guessed")
        }
    }

    static func fuzz() {
        var value: UInt64 = 83
        for index in 0..<5_000 {
            var raw = Data()
            for _ in 0..<(index % 300) { value = value &* 6364136223846793005 &+ 1; raw.append(UInt8(truncatingIfNeeded: value >> 32)) }
            let heads = [Data([0xff, 0xd8, 0xff]), pngHead, Data("RIFF0000WEBP".utf8), Data()]
            _ = FilePrivacy.cleaned(heads[index % heads.count] + raw)
            _ = FilePrivacy.tiff(raw)
        }
    }

    static func files() async throws {
        let folder = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("pigeon-file-privacy-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("misnamed.pdf"), original = jpeg(6)
        try original.write(to: file)
        let clean = try await FilePrivacy.clean(file, most: Maker.plainMost)
        check(try clean && Data(contentsOf: file) == FilePrivacy.cleaned(original), "inspection uses actual bytes, not a file extension")
        for data in [Data("%PDF PRIVATE document".utf8), jpeg() + secret, Data()] {
            try data.write(to: file)
            let clean = try await FilePrivacy.clean(file, most: Maker.plainMost)
            check(try !clean && Data(contentsOf: file) == data, "unsupported/ambiguous/empty copies are unchanged")
        }
        try original.write(to: file)
        let limited = try await FilePrivacy.clean(file, most: original.count - 1)
        check(try !limited && Data(contentsOf: file) == original, "caller byte bound cannot be bypassed")
        let cancelled = Task { try await FilePrivacy.clean(file, most: Maker.plainMost) }; cancelled.cancel()
        do { _ = try await cancelled.value; preconditionFailure("cancellation must propagate") } catch is CancellationError {}
        check((try Data(contentsOf: file)) == original, "cancelled cleaner leaves original intact")
        let missing = try await FilePrivacy.clean(folder.appendingPathComponent("missing"), most: Maker.plainMost)
        check(!missing, "an unreadable input is not marked cleaned")
    }

    @MainActor static func maker() async throws {
        let folder = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("pigeon-file-maker-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        var reserved: [URL] = []
        func room(_ ending: String) -> URL? { let file = folder.appendingPathComponent(UUID().uuidString).appendingPathExtension(ending); reserved.append(file); return file }
        let source = folder.appendingPathComponent("Original.jpg"), original = jpeg(8)
        try original.write(to: source)
        let file = try await Maker.file(source, encrypted: false, asFile: true, room: room)
        check(try file.name == "Original.jpg" && file.mime == "application/octet-stream" && Data(contentsOf: URL(fileURLWithPath: file.path)) == FilePrivacy.cleaned(original), "Send as file cleans without a photo conversion or lost name")
        check((try Data(contentsOf: source)) == original && Maker.conversions.isEmpty, "the picker source stays untouched")
        let general = folder.appendingPathComponent("Private.pdf"), pdf = Data("%PDF PRIVATE author document content".utf8)
        try pdf.write(to: general)
        let document = try await Maker.file(general, encrypted: false, room: room)
        check(try document.mime == "application/pdf" && Data(contentsOf: URL(fileURLWithPath: document.path)) == pdf, "general document contents and MIME are preserved")
        let gifURL = folder.appendingPathComponent("Motion.gif"), gif = Data("GIF89a PRIVATE animation".utf8)
        try gif.write(to: gifURL)
        let gifFile = try await Maker.file(gifURL, encrypted: true, asFile: true, room: room)
        check(try gifFile.mime == "application/octet-stream" && Data(contentsOf: URL(fileURLWithPath: gifFile.path)) == gif && Maker.conversions.isEmpty, "encrypted Send as file keeps GIF frames rather than making a video")
        let plainGIF = try await Maker.file(gifURL, encrypted: false, room: room)
        check(try plainGIF.mime == "image/gif" && Data(contentsOf: URL(fileURLWithPath: plainGIF.path)) == gif, "ordinary plain GIF behavior is retained")
        _ = try await Maker.file(gifURL, encrypted: true, room: room)
        _ = try await Maker.file(source, encrypted: false, hd: true, room: room)
        check(Maker.conversions == ["gif", "hd"], "standard encrypted GIF and HD photo paths are unchanged")
        let empty = folder.appendingPathComponent("Empty.bin"); try Data().write(to: empty)
        do { _ = try await Maker.file(empty, encrypted: false, room: room); preconditionFailure("empty file accepted") }
        catch let error as Maker.Trouble { check(error.words == "This file is empty.", "original empty-file message") }
        check(!FileManager.default.fileExists(atPath: reserved.last!.path), "failed copy is removed")
        let large = folder.appendingPathComponent("Large.bin")
        check(FileManager.default.createFile(atPath: large.path, contents: Data([1])), "create synthetic size fixture")
        let handle = try FileHandle(forWritingTo: large); try handle.truncate(atOffset: UInt64(Maker.plainMost + 1)); try handle.close()
        do { _ = try await Maker.file(large, encrypted: false, room: room); preconditionFailure("plain byte limit bypassed") }
        catch let error as Maker.Trouble { check(error.words.contains("too large"), "original size-limit message") }
        check(!FileManager.default.fileExists(atPath: reserved.last!.path), "oversized copy is removed")
        let sealed = try await Maker.file(large, encrypted: true, room: room)
        check((try FileManager.default.attributesOfItem(atPath: sealed.path)[.size] as? Int) == Maker.plainMost + 1, "encrypted route retains its larger byte allowance")
        do { _ = try await Maker.file(source, encrypted: false, asFile: true, room: { _ in source }); preconditionFailure("copying onto input should fail") }
        catch is Maker.Trouble {}
        check((try Data(contentsOf: source)) == original, "failed copy cannot remove an existing destination")
    }
}
