@preconcurrency import AVFoundation
import AudioToolbox
import VideoToolbox
import CoreGraphics
import Foundation

/// Generated frames and tones only. No device, playback, signing, accounts or source downloads.
@main enum VideoPreparationAppleTests {
    private static let secret = "PRIVATE-video-fixture"
    private struct Failed: Error { let detail: String }
    private struct Fixture {
        let name: String
        var codec: AVVideoCodecType = .h264
        var type: AVFileType = .mov
        var width = 320, height = 180, fps = 30, frames = 45, channels = 2
        var transform = CGAffineTransform.identity
        var hdr: String? = nil
        var audioStart = 0.0
        var noise = false
        var audioPCM = false
        var sparseLast: Double? = nil
    }

    static func main() async throws {
        let manager = FileManager.default
        let work = manager.temporaryDirectory.appendingPathComponent("pigeon-apple-video-" + UUID().uuidString)
        try manager.createDirectory(at: work, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: work) }
        let fixtures = [
            Fixture(name: "mp4-stereo", type: .mp4),
            Fixture(name: "mov-portrait", transform: .init(a: 0, b: 1, c: -1, d: 0, tx: 180, ty: 0)),
            Fixture(name: "mov-portrait-left", transform: .init(a: 0, b: -1, c: 1, d: 0, tx: 0, ty: 320)),
            Fixture(name: "mov-upside-down", transform: .init(a: -1, b: 0, c: 0, d: -1, tx: 320, ty: 180)),
            Fixture(name: "mov-mirrored", transform: .init(a: -1, b: 0, c: 0, d: 1, tx: 320, ty: 0)),
            Fixture(name: "silent", type: .mp4, channels: 0),
            Fixture(name: "mono-delayed", channels: 1, audioStart: 0.25),
            Fixture(name: "mov-pcm-audio", channels: 1, audioPCM: true),
            Fixture(name: "60fps", fps: 60, frames: 90),
            Fixture(name: "hevc", codec: .hevc),
            Fixture(name: "hevc-portrait", codec: .hevc, transform: .init(a: 0, b: 1, c: -1, d: 0, tx: 180, ty: 0)),
            Fixture(name: "hevc-portrait-mirrored", codec: .hevc, transform: .init(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0)),
            Fixture(name: "hevc-1080-portrait", codec: .hevc, width: 1920, height: 1080, frames: 15, channels: 1,
                    transform: .init(a: 0, b: 1, c: -1, d: 0, tx: 1080, ty: 0)),
            Fixture(name: "hdr-hlg", codec: .hevc, hdr: AVVideoTransferFunction_ITU_R_2100_HLG),
            Fixture(name: "hdr-pq", codec: .hevc, hdr: AVVideoTransferFunction_SMPTE_ST_2084_PQ)
        ]
        var failed = [String]()
        for fixture in fixtures {
            do {
                try await check(fixture, work: work)
            } catch {
                print("Apple video failed fixture", fixture.name, error)
                failed.append(fixture.name)
            }
        }
        try require(failed.isEmpty, "Failed Apple video fixtures " + failed.joined(separator: ", "))

        let noisy = Fixture(name: "budgeted", width: 640, height: 360, frames: 90, noise: true)
        let large = work.appendingPathComponent("budgeted.mov")
        try await make(noisy, to: large, work: work)
        let fitted = work.appendingPathComponent("fitted.mp4")
        let attempt = try await VideoPreparationExport.prepare(large, to: fitted, most: 140_000)
        try require(attempt == .fit, "noisy tight-budget fixture must exercise the real whole-clip bitrate encoder")
        try await decode(fitted, from: VideoPreparationExport.facts(large))
        try await privacy(fitted)
        let overlong = work.appendingPathComponent("overlong.mov")
        try await make(Fixture(name: "overlong", frames: 2, channels: 0, sparseLast: VideoPreparation.sourceSeconds + 1), to: overlong, work: work)
        do {
            try await VideoPreparationExport.prepare(overlong, to: work.appendingPathComponent("overlong-output.mp4"), most: 25_000_000)
            throw Failed(detail: "overlong real MOV fixture was accepted")
        } catch let failure as VideoPreparation.Failure { try require(failure == .sourceTooLong, "real MOV duration must be checked before exporting") }
        try await failures(work.appendingPathComponent("mp4-stereo.mp4"), work: work)
        print("Apple video: real H.264 MP4/MOV, HEVC Main10 HLG/PQ, rotations/mirror, silent/mono/stereo/delayed audio, 60→30 fps, whole-clip bitrate fallback, privacy, destination ownership and cancellation passed")
    }

    private static func check(_ fixture: Fixture, work: URL) async throws {
        print("Checking Apple video fixture", fixture.name)
        let source = work.appendingPathComponent(fixture.name).appendingPathExtension(fixture.type == .mov ? "mov" : "mp4")
        try await make(fixture, to: source, work: work)
        let before = try Data(contentsOf: source)
        let input = try await VideoPreparationExport.facts(source)
        print("Apple video input", fixture.name, input)
        if fixture.hdr != nil { try require(input.videos.first?.hdr == true, "fixture must really be tagged HDR") }
        for limit in [25_000_000, 100_000_000] {
            let output = work.appendingPathComponent(fixture.name + "-\(limit).mp4")
            let attempt = try await VideoPreparationExport.prepare(source, to: output, most: limit)
            let facts = try await VideoPreparationExport.facts(output)
            try require(VideoPreparation.accepts(facts, from: input, attempt: attempt, most: limit), "production validation: " + fixture.name)
            try await decode(output, from: input)
            try await privacy(output)
            if fixture.hdr == nil {
                let beforeColors = try imageColors(source), afterColors = try imageColors(output)
                try require(beforeColors == afterColors, "decoded pixel orientation/mirroring changed: " + fixture.name)
            } else {
                let colors = try imageBrightness(output)
                try require(Set(colors.map { $0 / 8 }).count >= 3 && colors.max()! > 40, "HDR conversion produced black or clipped picture")
            }
            if VideoPreparation.canRemux(input, most: limit) {
                try require(attempt == .remux, "supported Apple MP4/MOV must keep the passthrough path: " + fixture.name)
                try await sameSamples(source, output)
            } else { try require(attempt != .remux, "HEVC/HDR/high-frame-rate input must be encoded") }
            print("Apple video \(fixture.name), \(limit) bytes: \(attempt), \(facts.bytes) bytes, complete decode and privacy passed")
        }
        try require(try Data(contentsOf: source) == before, "picked input changed")
    }

    private static func require(_ condition: @autoclosure () throws -> Bool, _ detail: String) throws {
        if try !condition() { throw Failed(detail: detail) }
    }

    private static func make(_ fixture: Fixture, to file: URL, work: URL) async throws {
        let writer = try AVAssetWriter(outputURL: file, fileType: fixture.type)
        let title = AVMutableMetadataItem(); title.identifier = .commonIdentifierTitle; title.value = secret as NSString
        let location = AVMutableMetadataItem(); location.identifier = .quickTimeMetadataLocationISO6709; location.value = "+12.3456+078.9012/" as NSString
        writer.metadata = [title, location]
        var compression: [String: Any] = [AVVideoAverageBitRateKey: fixture.noise ? 5_000_000 : 700_000, AVVideoAllowFrameReorderingKey: false]
        if fixture.hdr != nil { compression[AVVideoProfileLevelKey] = kVTProfileLevel_HEVC_Main10_AutoLevel as String }
        else if fixture.codec == .h264 { compression[AVVideoProfileLevelKey] = AVVideoProfileLevelH264MainAutoLevel }
        var settings: [String: Any] = [AVVideoCodecKey: fixture.codec, AVVideoWidthKey: fixture.width,
            AVVideoHeightKey: fixture.height, AVVideoCompressionPropertiesKey: compression]
        if let transfer = fixture.hdr {
            settings[AVVideoColorPropertiesKey] = [AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_2020,
                AVVideoTransferFunctionKey: transfer, AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_2020]
        }
        try require(writer.canApply(outputSettings: settings, forMediaType: .video), "required encoder unavailable: " + fixture.name)
        let video = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        video.transform = fixture.transform
        let format = fixture.hdr == nil ? kCVPixelFormatType_32BGRA : kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange
        let adapter = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: video, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: format, kCVPixelBufferWidthKey as String: fixture.width,
            kCVPixelBufferHeightKey as String: fixture.height])
        try require(writer.canAdd(video), "fixture video input unavailable"); writer.add(video)
        var audio: AVAssetWriterInput?, reader: AVAssetReader?, output: AVAssetReaderTrackOutput?
        if fixture.channels > 0 {
            let wav = work.appendingPathComponent("tone.wav")
            try tone(wav, seconds: Double(fixture.frames) / Double(fixture.fps) - fixture.audioStart, channels: fixture.channels)
            let asset = AVURLAsset(url: wav)
            let tracks = try await asset.loadTracks(withMediaType: .audio)
            let madeReader = try AVAssetReader(asset: asset)
            let madeOutput = AVAssetReaderTrackOutput(track: tracks[0], outputSettings: [AVFormatIDKey: kAudioFormatLinearPCM])
            try require(madeReader.canAdd(madeOutput), "fixture audio reader unavailable"); madeReader.add(madeOutput)
            let audioSettings: [String: Any] = fixture.audioPCM
                ? [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: fixture.channels,
                   AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false]
                : [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: fixture.channels, AVEncoderBitRateKey: 96_000]
            let input = AVAssetWriterInput(mediaType: .audio, outputSettings: audioSettings)
            try require(writer.canAdd(input), "fixture AAC encoder unavailable"); writer.add(input)
            audio = input; reader = madeReader; output = madeOutput
        }
        try require(writer.startWriting(), "fixture writer failed: \(String(describing: writer.error))")
        writer.startSession(atSourceTime: .zero)
        if let reader { try require(reader.startReading(), "fixture audio reader failed") }
        var frame = 0, audioDone = audio == nil, progress = Date()
        while frame < fixture.frames || !audioDone {
            var advanced = false
            if frame < fixture.frames && video.isReadyForMoreMediaData {
                guard let pool = adapter.pixelBufferPool else { throw Failed(detail: "fixture pixel pool unavailable: " + fixture.name) }
                var buffer: CVPixelBuffer?
                try require(CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess, "fixture pixel allocation failed")
                guard let buffer else { throw Failed(detail: "fixture pixel buffer missing") }
                paint(buffer, fixture: fixture, frame: frame)
                let time = fixture.sparseLast.map { frame == 0 ? CMTime.zero : CMTime(seconds: $0, preferredTimescale: 600) }
                    ?? CMTime(value: Int64(frame), timescale: Int32(fixture.fps))
                try require(adapter.append(buffer, withPresentationTime: time), "fixture video append failed")
                frame += 1; advanced = true
                if frame == fixture.frames { video.markAsFinished() }
            }
            if !audioDone, let audio, audio.isReadyForMoreMediaData, let output {
                if let sample = output.copyNextSampleBuffer() {
                    var timing = CMSampleTimingInfo()
                    try require(CMSampleBufferGetSampleTimingInfo(sample, at: 0, timingInfoOut: &timing) == noErr, "fixture audio timing unavailable")
                    timing.presentationTimeStamp = timing.presentationTimeStamp + CMTime(seconds: fixture.audioStart, preferredTimescale: 48_000)
                    var shifted: CMSampleBuffer?
                    try require(CMSampleBufferCreateCopyWithNewTiming(allocator: kCFAllocatorDefault, sampleBuffer: sample,
                        sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleBufferOut: &shifted) == noErr, "fixture audio offset failed")
                    guard let shifted else { throw Failed(detail: "fixture shifted sample unavailable") }
                    try require(audio.append(shifted), "fixture audio append failed")
                } else {
                    try require(reader?.status == .completed, "fixture audio read failed")
                    audio.markAsFinished(); audioDone = true
                }
                advanced = true
            }
            if advanced { progress = Date() }
            else {
                try require(Date().timeIntervalSince(progress) < 30 && writer.status != .failed, "fixture encoder stalled: " + fixture.name)
                try await Task.sleep(nanoseconds: 2_000_000)
            }
        }
        let end = fixture.sparseLast.map { CMTime(seconds: $0 + 1 / Double(fixture.fps), preferredTimescale: 600) }
            ?? CMTime(value: Int64(fixture.frames), timescale: Int32(fixture.fps))
        writer.endSession(atSourceTime: end)
        await writer.finishWriting()
        try require(writer.status == .completed, "fixture encode failed: \(String(describing: writer.error))")
    }

    private static func paint(_ buffer: CVPixelBuffer, fixture: Fixture, frame: Int) {
        CVPixelBufferLockBaseAddress(buffer, [])
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        let width = fixture.width, height = fixture.height
        if let transfer = fixture.hdr {
            CVBufferSetAttachment(buffer, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_2020, .shouldPropagate)
            CVBufferSetAttachment(buffer, kCVImageBufferTransferFunctionKey,
                transfer == AVVideoTransferFunction_ITU_R_2100_HLG ? kCVImageBufferTransferFunction_ITU_R_2100_HLG : kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, .shouldPropagate)
            CVBufferSetAttachment(buffer, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_2020, .shouldPropagate)
            for plane in 0..<2 {
                let rows = CVPixelBufferGetHeightOfPlane(buffer, plane)
                let stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, plane) / 2
                let data = CVPixelBufferGetBaseAddressOfPlane(buffer, plane)!.assumingMemoryBound(to: UInt16.self)
                for y in 0..<rows {
                    for x in 0..<width {
                        let quadrant = (y >= height / 2 ? 2 : 0) + (x >= width / 2 ? 1 : 0)
                        data[y * stride + x] = UInt16(plane == 0 ? [180, 360, 550, 720][quadrant] : 512) << 6
                    }
                }
            }
        } else {
            let stride = CVPixelBufferGetBytesPerRow(buffer) / 4
            let data = CVPixelBufferGetBaseAddress(buffer)!.assumingMemoryBound(to: UInt32.self)
            var state = UInt64(frame + 1)
            let colors: [UInt32] = [0xff2020d0, 0xff20d020, 0xffd02020, 0xff20d0d0]
            for y in 0..<height {
                for x in 0..<width {
                    state = state &* 6_364_136_223_846_793_005 &+ 1
                    data[y * stride + x] = fixture.noise ? 0xff000000 | UInt32(truncatingIfNeeded: state >> 32) : colors[(y >= height / 2 ? 2 : 0) + (x >= width / 2 ? 1 : 0)]
                }
            }
        }
    }

    private static func tone(_ file: URL, seconds: Double, channels: Int) throws {
        let frames = Int((seconds * 48_000).rounded()), size = frames * channels * 2
        var data = Data()
        func number(_ value: Int, bytes: Int) { for shift in 0..<bytes { data.append(UInt8(truncatingIfNeeded: value >> (shift * 8))) } }
        data.append(Data("RIFF".utf8)); number(size + 36, bytes: 4); data.append(Data("WAVEfmt ".utf8))
        number(16, bytes: 4); number(1, bytes: 2); number(channels, bytes: 2); number(48_000, bytes: 4)
        number(48_000 * channels * 2, bytes: 4); number(channels * 2, bytes: 2); number(16, bytes: 2)
        data.append(Data("data".utf8)); number(size, bytes: 4)
        for frame in 0..<frames {
            for channel in 0..<channels { number(Int(sin(Double(frame) * 2 * .pi * Double(440 + channel * 110) / 48_000) * 6000), bytes: 2) }
        }
        try data.write(to: file)
    }

    private static func decode(_ file: URL, from source: VideoPreparation.Facts) async throws {
        let asset = AVURLAsset(url: file)
        let tracks = try await asset.load(.tracks)
        let video = tracks.first { $0.mediaType == .video }!
        let reader = try AVAssetReader(asset: asset)
        let picture = AVAssetReaderTrackOutput(track: video, outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA])
        reader.add(picture)
        var sound: AVAssetReaderTrackOutput?
        if let audio = tracks.first(where: { $0.mediaType == .audio }) {
            let output = AVAssetReaderTrackOutput(track: audio, outputSettings: [AVFormatIDKey: kAudioFormatLinearPCM,
                AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsNonInterleaved: false])
            reader.add(output); sound = output
        }
        try require(reader.startReading(), "prepared MP4 cannot be opened by the decoder")
        var frames = 0, audioFrames = 0, videoDone = false, audioDone = sound == nil, loud = false
        var first: Double?, end = 0.0
        while !videoDone || !audioDone {
            if !videoDone {
                if let sample = picture.copyNextSampleBuffer() {
                    frames += 1
                    let start = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample))
                    if first == nil { first = start }
                    let duration = CMTimeGetSeconds(CMSampleBufferGetDuration(sample))
                    end = max(end, start + (duration.isFinite && duration > 0 ? duration : 1 / 30))
                    try require(CMSampleBufferGetImageBuffer(sample) != nil, "decoder produced no pixels")
                } else { videoDone = true }
            }
            if !audioDone, let sound {
                if let sample = sound.copyNextSampleBuffer() {
                    audioFrames += CMSampleBufferGetNumSamples(sample)
                    if let block = CMSampleBufferGetDataBuffer(sample) {
                        var bytes = [UInt8](repeating: 0, count: CMBlockBufferGetDataLength(block))
                        let status = bytes.withUnsafeMutableBytes { CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: $0.count, destination: $0.baseAddress!) }
                        try require(status == kCMBlockBufferNoErr, "decoded sound bytes unavailable")
                        loud = loud || bytes.contains { $0 > 4 && $0 < 250 }
                    }
                } else { audioDone = true }
            }
        }
        try require(reader.status == .completed, "prepared MP4 failed during full decode")
        let original = source.videos[0]
        try require(frames > 0 && abs((first ?? -1) - original.start) < 0.05, "decoded video start changed")
        try require(abs(end - original.start - original.seconds) <= 0.05, "decoded video ends early or gained a tail")
        try require(frames >= max(1, Int(original.seconds * min(30, original.fps)) - 2), "decoded video lost frames")
        if let audio = source.audios.first {
            try require(audioFrames > 0 && loud, "decoded sound is missing or silent")
            // Fixtures and all output encoders use 48 kHz; AAC priming is at most a packet here.
            try require(abs(Double(audioFrames) / 48_000 - audio.seconds) < 0.05, "decoded sound was truncated")
        } else { try require(audioFrames == 0, "silent input acquired audio") }
    }

    private static func privacy(_ file: URL) async throws {
        let data = try Data(contentsOf: file)
        try require(data.range(of: Data(secret.utf8)) == nil && data.range(of: Data("12.3456".utf8)) == nil, "private metadata survived in MP4 bytes")
        let asset = AVURLAsset(url: file)
        let metadata = try await asset.load(.metadata)
        try require(!String(describing: metadata).contains(secret), "AVFoundation still exposes private metadata")
        let once = data
        try require(try VideoPreparationMetadata.clean(file, most: data.count), "real AVFoundation output failed container validation")
        try require(try Data(contentsOf: file) == once, "export result was not already completely scrubbed")
    }

    private static func pixels(_ file: URL) throws -> [(Int, Int, Int)] {
        let generator = AVAssetImageGenerator(asset: AVURLAsset(url: file))
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 64, height: 64)
        let image = try generator.copyCGImage(at: CMTime(seconds: 0.2, preferredTimescale: 600), actualTime: nil)
        let width = image.width, height = image.height
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        try bytes.withUnsafeMutableBytes { raw in
            guard let context = CGContext(data: raw.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { throw Failed(detail: "fixture image context unavailable") }
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        return [(width / 4, height / 4), (width * 3 / 4, height / 4), (width / 4, height * 3 / 4), (width * 3 / 4, height * 3 / 4)].map { x, y in
            let at = (y * width + x) * 4
            return (Int(bytes[at]), Int(bytes[at + 1]), Int(bytes[at + 2]))
        }
    }
    private static func imageColors(_ file: URL) throws -> [Int] {
        try pixels(file).map { r, g, b in r > b * 2 && g > b * 2 ? 3 : r > g && r > b ? 0 : g > r && g > b ? 1 : 2 }
    }
    private static func imageBrightness(_ file: URL) throws -> [Int] { try pixels(file).map { ($0.0 + $0.1 + $0.2) / 3 } }

    private static func sameSamples(_ lhs: URL, _ rhs: URL) async throws {
        func samples(_ file: URL, kind: AVMediaType) async throws -> [Data] {
            let asset = AVURLAsset(url: file)
            let reader = try AVAssetReader(asset: asset)
            let tracks = try await asset.loadTracks(withMediaType: kind)
            guard let track = tracks.first else { return [] }
            let output = AVAssetReaderTrackOutput(track: track, outputSettings: nil)
            reader.add(output)
            try require(reader.startReading(), "passthrough sample reader failed")
            var result: [Data] = []
            while let sample = output.copyNextSampleBuffer() {
                // AVAssetReader can return a timing marker with no media samples.
                let count = CMSampleBufferGetNumSamples(sample)
                if count == 0 { continue }
                guard let block = CMSampleBufferGetDataBuffer(sample) else { throw Failed(detail: "compressed sample missing") }
                var data = Data(repeating: 0, count: CMBlockBufferGetDataLength(block))
                let status = data.withUnsafeMutableBytes { CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: $0.count, destination: $0.baseAddress!) }
                try require(status == kCMBlockBufferNoErr, "compressed sample bytes unavailable")
                // MOV and MP4 can group the same AAC packets into different buffers.
                var offset = 0
                for index in 0..<count {
                    let size = CMSampleBufferGetSampleSize(sample, at: index)
                    try require(size > 0 && size <= data.count - offset, "invalid compressed packet size")
                    result.append(data.subdata(in: offset..<(offset + size)))
                    offset += size
                }
                try require(offset == data.count, "uncompared compressed bytes")
            }
            try require(!result.isEmpty, "expected coded samples for each track")
            try require(reader.status == .completed, "passthrough samples failed to read completely")
            return result
        }
        for kind in [AVMediaType.video, .audio] {
            let before = try await samples(lhs, kind: kind), after = try await samples(rhs, kind: kind)
            try require(before == after, "supported passthrough must preserve the coded samples")
        }
    }

    private static func failures(_ valid: URL, work: URL) async throws {
        let manager = FileManager.default
        let original = try Data(contentsOf: valid)
        let output = work.appendingPathComponent("refused.mp4")
        do {
            try await VideoPreparationExport.prepare(valid, to: output, most: 1)
            throw Failed(detail: "impossible limit unexpectedly succeeded")
        } catch let failure as VideoPreparation.Failure { try require(failure == .tooLarge, "impossible limit needs a size-specific error") }
        try require(!manager.fileExists(atPath: output.path), "impossible budget left output")
        try Data("existing".utf8).write(to: output)
        do { try await VideoPreparationExport.prepare(valid, to: output, most: 25_000_000); throw Failed(detail: "existing output accepted") }
        catch let failure as VideoPreparation.Failure { try require(failure == .destination, "existing output error") }
        try require(try Data(contentsOf: output) == Data("existing".utf8), "existing destination was deleted or replaced")
        try manager.removeItem(at: output)
        try manager.createSymbolicLink(at: output, withDestinationURL: valid)
        do { try await VideoPreparationExport.prepare(valid, to: output, most: 25_000_000); throw Failed(detail: "source alias accepted") }
        catch let failure as VideoPreparation.Failure { try require(failure == .destination, "source alias error") }
        try require(try Data(contentsOf: valid) == original && manager.fileExists(atPath: output.path), "source alias changed")
        try manager.removeItem(at: output)
        let sparse = work.appendingPathComponent("over-4gb.mov")
        try Data().write(to: sparse)
        let handle = try FileHandle(forWritingTo: sparse); try handle.truncate(atOffset: UInt64(VideoPreparation.sourceBytes + 1)); try handle.close()
        do { try await VideoPreparationExport.prepare(sparse, to: output, most: 25_000_000); throw Failed(detail: "oversized source accepted") }
        catch let failure as VideoPreparation.Failure { try require(failure == .sourceTooLarge, "source-size refusal must happen before AV parsing") }
        let bad = work.appendingPathComponent("broken.mov"); try Data("not a movie".utf8).write(to: bad)
        do { _ = try await Maker.video(bad, to: output, most: 25_000_000); throw Failed(detail: "unreadable source accepted") }
        catch let failure as Maker.Trouble { try require(failure.words == VideoPreparation.Failure.unreadable.words, "Maker erased source error specificity") }
        let file = try await Maker.video(valid, to: output, most: 25_000_000)
        try require(file.width == 320 && file.height == 180 && file.thumbnail == nil, "Maker dimensions depend on thumbnail success")
        try manager.removeItem(at: output)
        let cancelled = Task { () -> Bool in
            let destination = work.appendingPathComponent("cancel-preview.mp4")
            do { _ = try await Maker.video(valid, to: destination, most: 25_000_000); return false }
            catch is CancellationError { return !FileManager.default.fileExists(atPath: destination.path) }
            catch { return false }
        }
        let cleanlyCancelled = await cancelled.value
        try require(cleanlyCancelled, "post-export cancellation leaked an outgoing video")
        let active = Task { try await VideoPreparationExport.prepare(work.appendingPathComponent("budgeted.mov"), to: output, most: 140_000) }
        for _ in 0..<200 {
            let children = try manager.contentsOfDirectory(atPath: work.path)
            if children.contains(where: { $0.hasPrefix(".pigeon-video-") }) { break }
            try await Task.sleep(nanoseconds: 2_000_000)
        }
        active.cancel()
        do { _ = try await active.value; throw Failed(detail: "running export did not cancel") } catch is CancellationError {}
        try require(!manager.fileExists(atPath: output.path), "running cancellation left output")
        let leftovers = try manager.contentsOfDirectory(atPath: work.path)
        try require(!leftovers.contains(where: { $0.hasPrefix(".pigeon-video-") }), "intermediate video directory leaked")
        try require(try Data(contentsOf: valid) == original, "refusal/cancellation changed the picked source")
    }
}
