import Foundation

@main enum VideoPreparationTests {
    private static let most = 25_000_000
    private struct Failure: Error {}

    static func main() async throws {
        if CommandLine.arguments.count == 2 {
            let file = URL(fileURLWithPath: CommandLine.arguments[1])
            guard try VideoPreparationMetadata.clean(file, most: 100_000_000) else { throw Failure() }
            print("Synthetic MP4: metadata scrub accepted")
            return
        }
        decisions()
        budgets()
        results()
        try await fallback()
        try metadata()
        print("Video preparation: eligibility, output validation, fallback, cancellation, cleanup and metadata checks passed")
    }

    private static func check(_ condition: Bool, _ words: String) {
        precondition(condition, words)
    }

    private static func clip(audio: Bool = true) -> VideoPreparation.Facts {
        VideoPreparation.Facts(bytes: 2_000_000, seconds: 12.25,
            videos: [VideoPreparation.Video(codec: .h264, width: 1280, height: 720, fps: 30, seconds: 12.25, ordinary: true)],
            audios: audio ? [VideoPreparation.Audio(codec: .aac, channels: 2, sampleRate: 48_000, bitRate: 128_000, start: 0.02, seconds: 12.23)] : [])
    }

    private static func decisions() {
        let source = clip()
        check(VideoPreparation.plan(source, most: most) == VideoPreparation.Attempt.allCases, "safe H.264/AAC remuxes first")
        check(VideoPreparation.canRemux(clip(audio: false), most: most), "silent H.264 remuxes too")
        var edge = source
        edge.bytes = 24_500_000
        check(VideoPreparation.canRemux(edge, most: most), "two percent container headroom is inclusive")
        edge.bytes += 1
        check(!VideoPreparation.canRemux(edge, most: most), "headroom cannot round upward")
        edge.bytes = 98_000_000
        check(VideoPreparation.canRemux(edge, most: 100_000_000), "encrypted limit is supplied by the caller")
        edge.seconds = 1800; edge.videos[0].seconds = 1800; edge.audios[0].seconds = 1799.98
        check(VideoPreparation.canRemux(edge, most: 100_000_000), "thirty-minute bound is inclusive")
        edge.seconds += 0.01
        check(VideoPreparation.plan(edge, most: 100_000_000).isEmpty, "the thirty-minute bound also applies to encoders")
        for bytes: Int64 in [-1, 0, VideoPreparation.sourceBytes + 1, Int64.max] {
            var bad = source; bad.bytes = bytes
            check(!VideoPreparation.canRemux(bad, most: most), "unknown or unbounded source bytes")
        }
        for seconds in [0, -1, Double.nan, Double.infinity] {
            var bad = source; bad.seconds = seconds
            check(!VideoPreparation.canRemux(bad, most: most), "nonpositive or nonfinite duration")
        }
        for size in [(0.0, 720.0), (1920, 1080), (1280, 1280), (Double.infinity, 720)] {
            var bad = source; bad.videos[0].width = size.0; bad.videos[0].height = size.1
            check(!VideoPreparation.canRemux(bad, most: most), "unsupported or oversized picture")
        }
        for fps in [0, -1, 60, Double.nan, Double.infinity] {
            var bad = source; bad.videos[0].fps = fps
            check(!VideoPreparation.canRemux(bad, most: most), "high or unknown frame rate uses presets")
        }
        var bad = source; bad.videos[0].ordinary = false
        check(!VideoPreparation.canRemux(bad, most: most), "HDR and unusual AVC descriptions use presets")
        bad = source; bad.videos[0].codec = .other
        check(VideoPreparation.plan(bad, most: most) == [.export720, .export540, .export480, .fit], "HEVC uses presets and a whole-clip fallback")
        bad = source; bad.videos.append(source.videos[0])
        check(!VideoPreparation.canRemux(bad, most: most), "multiple picture tracks cannot pass through")
        bad = source; bad.audios.append(source.audios[0])
        check(!VideoPreparation.canRemux(bad, most: most), "multiple audio tracks cannot pass through")
        bad = source; bad.protected = true
        check(!VideoPreparation.canRemux(bad, most: most), "protected content cannot pass through")
        for channels in [0, 3, 6] {
            bad = source; bad.audios[0].channels = channels
            check(!VideoPreparation.canRemux(bad, most: most), "only mono/stereo AAC can pass through")
        }
        for rate in [0, 192_001, Double.nan, Double.infinity] {
            bad = source; bad.audios[0].bitRate = rate
            check(!VideoPreparation.canRemux(bad, most: most), "audio copy rate is bounded")
        }
        for rate in [0, 7_999, 96_000, Double.nan] {
            bad = source; bad.audios[0].sampleRate = rate
            check(!VideoPreparation.canRemux(bad, most: most), "AAC sample rate is bounded")
        }
        bad = source; bad.audios[0].codec = .other
        check(!VideoPreparation.canRemux(bad, most: most), "other audio codecs are converted")
        bad = source; bad.videos[0].start = -1
        check(!VideoPreparation.canRemux(bad, most: most), "invalid track timestamps cannot pass through")
        bad = source; bad.audios[0].seconds = Double.nan
        check(!VideoPreparation.canRemux(bad, most: most), "unknown sound length cannot pass through")
        for transform in [VideoPreparation.Transform(a: 0, b: 1, c: -1, d: 0, tx: 720),
                          VideoPreparation.Transform(a: -1, d: -1, tx: 1280, ty: 720),
                          VideoPreparation.Transform(a: -1, tx: 1280)] {
            var turned = source; turned.videos[0].transform = transform
            check(VideoPreparation.canRemux(turned, most: most), "rotated and mirrored videos retain their orientation")
        }
        for transform in [VideoPreparation.Transform(a: 2), VideoPreparation.Transform(b: 1),
                          VideoPreparation.Transform(tx: .infinity), VideoPreparation.Transform(ty: .nan)] {
            bad = source; bad.videos[0].transform = transform
            check(!VideoPreparation.canRemux(bad, most: most), "unusual or invalid transforms are not copied")
        }
        var withMetadata = source; withMetadata.extraTracks = 2
        check(VideoPreparation.canRemux(withMetadata, most: most), "timed metadata is excluded by composition, never copied as a track")
        check(!VideoPreparation.canRemux(source, most: 0) && !VideoPreparation.canRemux(source, most: -1), "invalid output limit")
        for (facts, failure) in [
            (VideoPreparation.Facts(bytes: 0, seconds: 12, videos: source.videos), VideoPreparation.Failure.unreadable),
            (VideoPreparation.Facts(bytes: VideoPreparation.sourceBytes + 1, seconds: 12, videos: source.videos), .sourceTooLarge),
            (VideoPreparation.Facts(bytes: 1, seconds: 1801, videos: source.videos), .sourceTooLong),
            (VideoPreparation.Facts(bytes: 1, seconds: 12, videos: source.videos, protected: true), .protected)
        ] {
            do { try VideoPreparation.validateSource(facts, most: most); preconditionFailure("expected preflight refusal") }
            catch { check(error as? VideoPreparation.Failure == failure, "preflight keeps a useful error reason") }
            check(VideoPreparation.plan(facts, most: most).isEmpty, "invalid sources never start an expensive export")
        }
    }

    private static func budgets() {
        let source = clip()
        let plan = VideoPreparation.encoding(source, most: most)!
        check(plan.width == 640 && plan.height == 360 && plan.audioBitRate == 96_000, "fallback retains 16:9 and budgets sound")
        var portrait = source
        portrait.videos[0].transform = .init(a: 0, b: 1, c: -1, d: 0, tx: 720)
        let turned = VideoPreparation.encoding(portrait, most: most)!
        check(turned.width == 360 && turned.height == 640, "fallback budgets the displayed portrait size")
        check(VideoPreparation.encoding(source, most: 65_536) == nil, "MP4 overhead cannot become an underflowing bitrate")
        check(VideoPreparation.encoding(source, most: 1_000_000)!.width < 640, "low bitrate reduces pixels as well as nominal encoder bitrate")
        check(VideoPreparation.encoding(source, most: 0) == nil && VideoPreparation.encoding(source, most: -1) == nil, "nonpositive budgets fail closed")
        var long = source; long.seconds = 1800; long.videos[0].seconds = 1800; long.audios[0].seconds = 1799.98
        check(VideoPreparation.encoding(long, most: most) == nil, "impossible whole-clip budgets fail rather than truncate")
        check(VideoPreparation.encoding(long, most: 100_000_000) != nil, "encrypted limit can fit a full long clip")
        let silent = VideoPreparation.encoding(clip(audio: false), most: most)!
        check(silent.audioBitRate == 0, "silent source spends no bandwidth on an invented sound track")
        var small = source; small.videos[0].width = 320; small.videos[0].height = 180
        check(VideoPreparation.encoding(small, most: most)?.width == 320, "small videos are never upscaled by the bitrate fallback")
        for most in [100_000, 250_000, 1_000_000, 25_000_000, 100_000_000, Int.max] {
            if let budget = VideoPreparation.encoding(source, most: most) {
                check(budget.width % 2 == 0 && budget.height % 2 == 0 && budget.videoBitRate >= 96_000, "bounded even dimensions and finite bitrate")
                check(Double(budget.videoBitRate + budget.audioBitRate) * source.seconds / 8 < Double(most), "video plus audio stays below the complete-file budget")
            }
        }
    }

    private static func results() {
        let source = clip()
        func accepts(_ made: VideoPreparation.Facts, _ attempt: VideoPreparation.Attempt = .remux, from original: VideoPreparation.Facts? = nil) -> Bool {
            VideoPreparation.accepts(made, from: original ?? source, attempt: attempt, most: most)
        }
        check(accepts(source), "ordinary output accepted")
        var bad = source; bad.bytes = 0
        check(!accepts(bad), "empty output refused")
        bad.bytes = Int64(most) + 1
        check(!accepts(bad), "actual output limit always checked")
        bad = source; bad.seconds -= 1
        check(!accepts(bad), "file-size-limited truncation refused")
        bad = source; bad.videos[0].seconds -= 1
        check(!accepts(bad), "video cannot end early while audio holds duration")
        bad = source; bad.audios[0].seconds -= 1
        check(!accepts(bad), "sound cannot end early")
        bad = source; bad.audios[0].start += 0.3; bad.audios[0].seconds -= 0.3
        check(!accepts(bad), "audio/video alignment is preserved")
        var short = clip(audio: false); short.seconds = 0.3; short.videos[0].seconds = 0.3
        var cut = short; cut.seconds = 0.03; cut.videos[0].seconds = 0.03
        check(!VideoPreparation.accepts(cut, from: short, attempt: .remux, most: most), "short clips cannot disappear within the long-clip duration tolerance")
        bad = source; bad.audios = []
        check(!accepts(bad), "audio cannot silently disappear")
        bad = source; bad.extraTracks = 1
        check(!accepts(bad), "extra output tracks refused")
        bad = source; bad.protected = true
        check(!accepts(bad), "protected output refused")
        bad = source; bad.videos[0].codec = .other
        check(!accepts(bad, .export720), "fallback must still produce H.264")
        bad = source; bad.videos[0].ordinary = false
        check(!accepts(bad) && accepts(bad, .export720), "unfamiliar AVC configuration cannot block a freshly encoded fallback")
        bad = source; bad.videos[0].hdr = true
        check(!accepts(bad, .export720), "fallback cannot send HDR as ordinary AVC")
        for fps in [0, -1, 60, Double.nan, Double.infinity] {
            bad = source; bad.videos[0].fps = fps
            check(!accepts(bad, .export720) && !accepts(bad, .fit), "every encoded output has a known frame rate no greater than 30")
        }
        bad = source; bad.videos[0].transform = VideoPreparation.Transform(a: -1, d: -1, tx: 1280, ty: 720)
        check(!accepts(bad), "same-size rotation loss refused on remux")
        bad = source; bad.videos[0].width = 960; bad.videos[0].height = 540
        check(!accepts(bad) && accepts(bad, .export540), "remux preserves coded size; presets may scale")
        bad = source; bad.videos[0].width = 640; bad.videos[0].height = 480
        check(!accepts(bad, .export480), "fallback must preserve aspect ratio")
        bad = source; bad.audios[0].sampleRate = .nan
        check(!accepts(bad, .export720), "fallback cannot send invalid audio format")
        var portrait = source
        portrait.videos[0].transform = VideoPreparation.Transform(a: 0, b: 1, c: -1, d: 0, tx: 720)
        var baked = portrait; baked.videos[0].width = 540; baked.videos[0].height = 960; baked.videos[0].transform = .init()
        check(accepts(baked, .export540, from: portrait), "export may bake portrait orientation into its pixels")
        check(VideoPreparation.accepts(clip(audio: false), from: clip(audio: false), attempt: .remux, most: most), "silent remains silent")
        check(!VideoPreparation.accepts(source, from: clip(audio: false), attempt: .remux, most: most), "silent input cannot acquire a sound track")
        var metadataSource = source; metadataSource.extraTracks = 3
        check(accepts(source, from: metadataSource), "discarded auxiliary tracks are absent from the finished output")
    }

    private static func fallback() async throws {
        let source = clip()
        var tried: [VideoPreparation.Attempt] = [], discarded = 0
        let remuxed = try await VideoPreparation.run(source, most: most, discard: { discarded += 1 }) { attempt in
            tried.append(attempt); return source
        }
        check(remuxed != nil && tried == [.remux] && discarded == 1, "accepted remux avoids every encoder")
        tried = []; discarded = 0
        let fallback = try await VideoPreparation.run(source, most: most, discard: { discarded += 1 }) { attempt in
            tried.append(attempt)
            if attempt == .remux { throw Failure() }
            if attempt == .export720 { var tooBig = source; tooBig.bytes = Int64(most) + 1; return tooBig }
            return source
        }
        check(fallback != nil && tried == [.remux, .export720, .export540] && discarded == 3, "failed remux and oversized export fall through in order")
        tried = []; discarded = 0
        let absent = try await VideoPreparation.run(source, most: most, discard: { discarded += 1 }) { attempt in
            tried.append(attempt); return nil
        }
        check(absent == nil && tried == VideoPreparation.Attempt.allCases && discarded == VideoPreparation.Attempt.allCases.count + 1, "terminal failure removes the final partial file too")
        tried = []; discarded = 0
        var reasons: [VideoPreparation.Failure] = []
        let fitted = try await VideoPreparation.run(source, most: most, discard: { discarded += 1 }, rejected: { reasons.append($0) }) { attempt in
            tried.append(attempt)
            if attempt == .fit { return source }
            var truncated = source; truncated.seconds = 2; truncated.videos[0].seconds = 2; truncated.audios[0].seconds = 1.98
            return truncated
        }
        check(fitted != nil && tried == VideoPreparation.Attempt.allCases && reasons == Array(repeating: .tooLarge, count: 4), "fileLengthLimit truncations reach a full-duration fallback with specific reasons")
        tried = []; discarded = 0
        do {
            _ = try await VideoPreparation.run(source, most: most, discard: { discarded += 1 }) { attempt in
                tried.append(attempt); throw VideoPreparation.Failure.storage
            }
            preconditionFailure("storage error must propagate")
        } catch { check(error as? VideoPreparation.Failure == .storage && tried == [.remux] && discarded == 2, "disk-full stops immediately and cleans partial output") }
        var oversized = source; oversized.bytes = VideoPreparation.sourceBytes + 1
        tried = []; discarded = 0
        do {
            _ = try await VideoPreparation.run(oversized, most: most, discard: { discarded += 1 }) { attempt in tried.append(attempt); return source }
            preconditionFailure("source limit must propagate")
        } catch { check(error as? VideoPreparation.Failure == .sourceTooLarge && tried.isEmpty && discarded == 1, "source limits apply before all attempts") }
        let cancelled = Task { () -> Bool in
            var attempts = 0, removed = 0
            do {
                _ = try await VideoPreparation.run(source, most: most, discard: { removed += 1 }) { _ in
                    attempts += 1
                    withUnsafeCurrentTask { $0?.cancel() }
                    return source
                }
                return false
            } catch is CancellationError { return attempts == 1 && removed == 2 }
            catch { return false }
        }
        let cancelledCleanly = await cancelled.value
        check(cancelledCleanly, "cancelled export removes output and never starts a fallback")
    }

    private static func metadata() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-video-preparation-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("video.mp4")
        let raw = movie()
        try raw.write(to: file)
        check(tryClean(file), "ordinary video/audio MP4 is scrubbed")
        let clean = try Data(contentsOf: file)
        check(clean.count == raw.count, "scrub keeps every sample offset fixed")
        check(clean.range(of: Data("PRIVATE".utf8)) == nil, "location/device/title/handler/compressor metadata is removed")
        check(clean.range(of: Data("MEDIA-SAMPLES".utf8)) != nil, "coded video and audio bytes stay intact")
        check(tryClean(file), "scrubbing a clean MP4 is idempotent")
        check(try Data(contentsOf: file) == clean, "idempotence preserves all bytes")
        for version: UInt8 in [0, 1] {
            try movie(version: version).write(to: file)
            check(tryClean(file), "both movie timestamp versions are accepted")
            let bytes = try Data(contentsOf: file)
            for marker in ["mvhd", "tkhd", "mdhd"] {
                var at = 0
                while let found = bytes.range(of: Data(marker.utf8), in: at..<bytes.count) {
                    let body = found.upperBound
                    let count = bytes[body] == 1 ? 16 : 8
                    check(bytes[body + 4..<body + 4 + count].allSatisfy { $0 == 0 }, "creation/modification dates are zeroed")
                    at = body + count + 4
                }
            }
        }
        for fastStart in [false, true] {
            let apple = movie(version: 1, apple: true, fastStart: fastStart)
            try apple.write(to: file)
            check(tryClean(file), "Apple-style high-profile AVC, AAC channel layout, 64-bit media/chunk sizes and movie dates")
            let stripped = try Data(contentsOf: file)
            check(stripped.count == apple.count && stripped.range(of: Data("PRIVATE".utf8)) == nil, "Apple-like layout keeps offsets while dropping device and location metadata")
        }
        for fixture in [movie(extra: true), movie(external: true), movie(badCodec: true), movie(urlDescriptor: true),
                        movie() + box("moof", Data()), Data([0, 0, 0]), Data(repeating: 255, count: 64)] {
            try fixture.write(to: file)
            check(!tryClean(file), "unexpected tracks, URLs, codecs and malformed/fragmented boxes fail closed")
            check(try Data(contentsOf: file) == fixture, "failed validation never partially changes the file")
        }
        try raw.write(to: file)
        check((try? VideoPreparationMetadata.clean(file, most: raw.count - 1)) == false, "oversized output is refused before scrubbing")
        let avc = configuration()
        check(VideoPreparationMetadata.ordinaryAVC(avc), "bounded baseline AVC configuration")
        for at in [0, 1, 3, 4, 5, 7] {
            var bad = avc; bad[at] = at == 4 ? 254 : 255
            check(!VideoPreparationMetadata.ordinaryAVC(bad), "malformed or unsupported AVC configuration")
        }
        check(!VideoPreparationMetadata.ordinaryAVC(avc + Data([1, 2, 3])), "unexplained codec trailing bytes are refused")
        var state: UInt64 = 0x7210
        for _ in 0..<300 {
            var mutated = raw
            state = state &* 6_364_136_223_846_793_005 &+ 1
            let at = Int(state % UInt64(mutated.count))
            mutated[at] ^= UInt8(truncatingIfNeeded: state >> 32) | 1
            try mutated.write(to: file)
            _ = try VideoPreparationMetadata.clean(file, most: 1_000_000)
            check(try Data(contentsOf: file).count == raw.count, "mutated boxes cannot resize a file or run out of bounds")
        }
    }

    private static func tryClean(_ file: URL) -> Bool { (try? VideoPreparationMetadata.clean(file, most: 1_000_000)) == true }
    private static func number(_ value: Int, _ width: Int = 4) -> Data {
        Data((0..<width).reversed().map { UInt8(truncatingIfNeeded: value >> ($0 * 8)) })
    }
    private static func box(_ name: String, _ body: Data) -> Data { number(body.count + 8) + Data(name.utf8) + body }
    private static func descriptor(_ tag: UInt8, _ body: Data) -> Data { Data([tag, UInt8(body.count)]) + body }
    private static func configuration() -> Data { Data([1, 66, 0, 31, 255, 225, 0, 2, 0x67, 0, 1, 0, 2, 0x68, 0]) }

    private static func movie(version: UInt8 = 0, extra: Bool = false, external: Bool = false,
                              badCodec: Bool = false, urlDescriptor: Bool = false, apple: Bool = false, fastStart: Bool = false) -> Data {
        let brands = box("ftyp", Data("isom".utf8) + number(0) + Data("isommp42".utf8))
        let samples = Data("MEDIA-SAMPLES".utf8)
        let media = apple ? number(1) + Data("mdat".utf8) + number(samples.count + 16, 8) + samples : box("mdat", samples)
        var mediaOffset = brands.count + (apple ? 16 : 8)
        func header(_ name: String, _ size: Int) -> Data {
            var data = Data(repeating: 0, count: size + (version == 1 ? 12 : 0))
            data[0] = version
            data.replaceSubrange(4..<12, with: Data("PRIVATE!".utf8))
            if version == 1 { data.replaceSubrange(12..<20, with: Data("PRIVATE!".utf8)) }
            return box(name, data)
        }
        func track(_ type: String, audio: Bool = false) -> Data {
            var handler = Data(repeating: 0, count: 24)
            handler.replaceSubrange(8..<12, with: Data(type.utf8))
            handler.append(Data("PRIVATE-device-handler".utf8))
            let entry: Data
            if audio {
                var body = Data(repeating: 0, count: 28); body[7] = 1
                let config = descriptor(5, Data([0x11, 0x90]))
                let decoder = descriptor(4, Data([0x40, 0x15]) + Data(repeating: 0, count: 11) + config)
                let es = descriptor(3, Data([0, 1, urlDescriptor ? 0x40 : 0]) + decoder + descriptor(6, Data([2])))
                entry = box("mp4a", body + box("esds", number(0) + es)
                    + (apple ? box("chan", Data(repeating: 0, count: 16)) : Data()))
            } else {
                var body = Data(repeating: 0, count: 78); body[7] = 1
                body.replaceSubrange(42..<49, with: Data("PRIVATE".utf8))
                var avc = configuration()
                if apple { avc[1] = 100; avc.append(contentsOf: [0xfd, 0xf8, 0xf8, 0]) }
                let color = box("colr", Data("nclx".utf8) + Data([0, 1, 0, 1, 0, 1, 0]))
                let aspect = box("pasp", number(1) + number(1))
                entry = box(badCodec ? "hvc1" : "avc1", body + box("avcC", avc)
                    + (apple ? color + aspect : Data()) + box("uuid", Data("PRIVATE-device".utf8)))
            }
            let stsd = box("stsd", number(0) + number(1) + entry)
            let table = box("stbl", stsd + box("stts", number(0) + number(0))
                + box("stsc", number(0) + number(0)) + box("stsz", number(0) + number(1) + number(1))
                + box(apple ? "co64" : "stco", number(0) + number(1) + number(mediaOffset, apple ? 8 : 4)))
            let url = box("url ", number(external ? 0 : 1) + (external ? Data("PRIVATE-external".utf8) : Data()))
            let refs = box("dinf", box("dref", number(0) + number(1) + url))
            let minf = box("minf", box(audio ? "smhd" : "vmhd", Data(repeating: 0, count: audio ? 8 : 12)) + refs + table)
            let mdia = box("mdia", header("mdhd", 24) + box("hdlr", handler) + minf + box("meta", Data("PRIVATE-location".utf8)))
            return box("trak", header("tkhd", 84) + mdia + box("udta", Data("PRIVATE-camera".utf8)))
        }
        func movieHeader() -> Data {
            box("moov", header("mvhd", 100) + track("vide") + track("soun", audio: true)
                + (extra ? track("meta") : Data()) + box("udta", Data("PRIVATE-location-and-title".utf8)))
        }
        if fastStart { mediaOffset += movieHeader().count }
        let moov = movieHeader()
        return brands + (fastStart ? moov + media : media + moov) + box("uuid", Data("PRIVATE-top-level".utf8))
    }
}
