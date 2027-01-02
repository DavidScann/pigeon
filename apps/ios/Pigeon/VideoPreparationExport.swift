@preconcurrency import AVFoundation
import AudioToolbox

/// Selects playback tracks into a new composition. Every result is scrubbed and reopened;
/// a failed or truncated export is never replaced with the picked source.
enum VideoPreparationExport {
    private typealias Failure = VideoPreparation.Failure
    private struct Track {
        let track: AVAssetTrack; let range: CMTimeRange; let transform: CGAffineTransform
        var volume: Float = 1
    }
    private struct Read { let facts: VideoPreparation.Facts; let video: Track; let audio: Track?; let duration: CMTime }
    private final class Export: @unchecked Sendable {
        let session: AVAssetExportSession
        init(_ session: AVAssetExportSession) { self.session = session }
    }
    private final class Encoder: @unchecked Sendable {
        let readers: [AVAssetReader], writer: AVAssetWriter
        init(_ readers: [AVAssetReader], _ writer: AVAssetWriter) { self.readers = readers; self.writer = writer }
        func cancel() { readers.forEach { $0.cancelReading() }; writer.cancelWriting() }
    }

    @discardableResult static func prepare(_ source: URL, to file: URL, most: Int) async throws -> VideoPreparation.Attempt {
        let manager = FileManager.default
        // A private sibling directory owns all intermediate files. Never unlink a caller's existing
        // destination (including a symlink) or write through an alias to the picked source.
        guard source.isFileURL, file.isFileURL,
              source.resolvingSymlinksInPath().standardizedFileURL != file.resolvingSymlinksInPath().standardizedFileURL,
              !exists(file) else { throw Failure.destination }
        try Task.checkCancellation()
        // AVAssetTrack has a weak link to its asset. Keep the picked movie alive through
        // composition insertion and export, even in an optimized build.
        let asset = AVURLAsset(url: source)
        defer { withExtendedLifetime(asset) {} }
        let read: Read
        do { read = try await inspect(asset, at: source, source: true) }
        catch { try Task.checkCancellation(); throw classify(error, fallback: .unreadable) }
        try VideoPreparation.validateSource(read.facts, most: most)
        let work = file.deletingLastPathComponent().appendingPathComponent(".pigeon-video-" + UUID().uuidString, isDirectory: true)
        do { try manager.createDirectory(at: work, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700]) }
        catch { throw classify(error, fallback: .destination) }
        defer { try? manager.removeItem(at: work) }
        let output = work.appendingPathComponent("video.mp4")
        let composition = AVMutableComposition()
        func insert(_ source: Track, type: AVMediaType) throws -> AVMutableCompositionTrack {
            guard let track = composition.addMutableTrack(withMediaType: type, preferredTrackID: kCMPersistentTrackID_Invalid) else { throw Failure.unsupported }
            try track.insertTimeRange(source.range, of: source.track, at: source.range.start)
            // Only numeric playback properties are retained, never metadata or track associations.
            track.preferredTransform = source.transform
            if type == .audio { track.preferredVolume = source.volume }
            track.languageCode = "und"
            track.extendedLanguageTag = nil
            return track
        }
        let video: AVMutableCompositionTrack
        let audio: AVMutableCompositionTrack?
        do {
            video = try insert(read.video, type: .video)
            audio = try read.audio.map { try insert($0, type: .audio) }
        } catch {
            #if VIDEO_FIXTURES
            print("Apple video composition failed", error)
            #endif
            throw classify(error, fallback: .unsupported)
        }
        var failures: [Failure] = [], chosen: VideoPreparation.Attempt?
        let made = try await VideoPreparation.run(read.facts, most: most, discard: {
            try? manager.removeItem(at: output)
        }, rejected: { failure in
            #if VIDEO_FIXTURES
            print("Apple video attempt", String(describing: chosen), "rejected", failure)
            #endif
            failures.append(failure)
        }, attempt: { attempt in
            chosen = attempt
            do {
                if attempt == .fit {
                    guard let budget = VideoPreparation.encoding(read.facts, most: most) else { throw Failure.tooLarge }
                    // The reader's audio mix bakes the original gain into PCM exactly once.
                    audio?.preferredVolume = 1
                    let picture = picture(video, read: read, width: budget.width, height: budget.height)
                    try await encode(composition, video: video, audio: audio, picture: picture, read: read, budget: budget, to: output, most: most)
                } else {
                    let preset: String
                    switch attempt {
                    case .remux: preset = AVAssetExportPresetPassthrough
                    case .export720: preset = AVAssetExportPreset1280x720
                    case .export540: preset = AVAssetExportPreset960x540
                    case .export480: preset = AVAssetExportPreset640x480
                    case .fit: throw Failure.encoding
                    }
                    guard let session = AVAssetExportSession(asset: composition, presetName: preset),
                          session.supportedFileTypes.contains(.mp4) else { throw Failure.unsupported }
                    session.outputURL = output
                    session.outputFileType = .mp4
                    session.timeRange = CMTimeRange(start: .zero, duration: read.duration)
                    session.fileLengthLimit = Int64(most)
                    session.shouldOptimizeForNetworkUse = true
                    session.metadata = []
                    session.metadataItemFilter = .forSharing()
                    if attempt != .remux {
                        let edge: Double = attempt == .export720 ? 1280 : attempt == .export540 ? 960 : 640
                        let area: Double = attempt == .export720 ? 1280 * 720 : attempt == .export540 ? 960 * 540 : 640 * 480
                        let shown = read.facts.videos[0].shown
                        let scale = min(1, edge / max(shown.width, shown.height), sqrt(area / (shown.width * shown.height)))
                        session.videoComposition = picture(video, read: read,
                            width: max(2, Int((shown.width * scale / 2).rounded(.down)) * 2),
                            height: max(2, Int((shown.height * scale / 2).rounded(.down)) * 2))
                    }
                    let export = Export(session)
                    await withTaskCancellationHandler(operation: { await session.export() },
                        onCancel: { export.session.cancelExport() })
                    try Task.checkCancellation()
                    guard session.status == .completed else { throw session.error.map { classify($0, fallback: .encoding) } ?? Failure.encoding }
                }
                try Task.checkCancellation()
                let bytes = try manager.attributesOfItem(atPath: output.path)[.size] as? NSNumber
                guard let bytes, bytes.int64Value > 0 else { throw Failure.encoding }
                guard bytes.int64Value <= Int64(most) else { throw Failure.tooLarge }
                // Empty metadata arrays alone do not remove MP4 timestamps, handler or compressor
                // strings. Scrub newly encoded results as well as passthrough results.
                guard try VideoPreparationMetadata.clean(output, most: most) else {
                    #if VIDEO_FIXTURES
                    print("Apple video rejected container", attempt, bytes)
                    #endif
                    throw Failure.invalidOutput
                }
                let facts = try await inspect(AVURLAsset(url: output), at: output).facts
                #if VIDEO_FIXTURES
                if !VideoPreparation.accepts(facts, from: read.facts, attempt: attempt, most: most) {
                    print("Apple video invalid result", facts)
                }
                #endif
                return facts
            } catch {
                #if VIDEO_FIXTURES
                print("Apple video export failed", attempt, error)
                #endif
                throw classify(error, fallback: .encoding)
            }
        })
        guard made != nil, let chosen else {
            if failures.contains(.tooLarge) { throw Failure.tooLarge }
            throw failures.last ?? Failure.encoding
        }
        try Task.checkCancellation()
        do { try manager.moveItem(at: output, to: file) }
        catch { throw classify(error, fallback: .destination) }
        return chosen
    }

    /// Exposed internally so the macOS fixture suite inspects the exact facts used by production.
    static func facts(_ file: URL) async throws -> VideoPreparation.Facts {
        try await inspect(AVURLAsset(url: file), at: file).facts
    }

    private static func exists(_ file: URL) -> Bool {
        FileManager.default.fileExists(atPath: file.path) || (try? FileManager.default.destinationOfSymbolicLink(atPath: file.path)) != nil
    }

    private static func classify(_ error: Error, fallback: Failure) -> Error {
        if error is CancellationError { return CancellationError() }
        if let failure = error as? Failure { return failure }
        // Never surface localized AV errors: they may contain a picked filename or URL.
        var current: NSError? = error as NSError
        for _ in 0..<8 {
            guard let value = current else { break }
            if value.domain == NSCocoaErrorDomain && value.code == NSFileWriteOutOfSpaceError
                || value.domain == NSPOSIXErrorDomain && value.code == 28
                || value.domain == AVFoundationErrorDomain && value.code == AVError.Code.diskFull.rawValue { return Failure.storage }
            current = value.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return fallback
    }

    private static func picture(_ video: AVCompositionTrack, read: Read, width: Int, height: Int) -> AVMutableVideoComposition {
        let original = read.facts.videos[0]
        let rect = CGRect(x: 0, y: 0, width: original.width, height: original.height).applying(read.video.transform)
        let scale = min(CGFloat(width) / rect.width, CGFloat(height) / rect.height)
        let transform = read.video.transform.concatenating(CGAffineTransform(translationX: -rect.minX, y: -rect.minY))
            .concatenating(CGAffineTransform(scaleX: scale, y: scale))
            .concatenating(CGAffineTransform(translationX: (CGFloat(width) - rect.width * scale) / 2,
                                             y: (CGFloat(height) - rect.height * scale) / 2))
        let layer = AVMutableVideoCompositionLayerInstruction(assetTrack: video)
        layer.setTransform(transform, at: .zero)
        let instruction = AVMutableVideoCompositionInstruction()
        instruction.timeRange = CMTimeRange(start: .zero, duration: read.duration)
        instruction.layerInstructions = [layer]
        let picture = AVMutableVideoComposition()
        picture.instructions = [instruction]
        picture.renderSize = CGSize(width: width, height: height)
        picture.frameDuration = CMTime(value: 1, timescale: 30)
        // The built-in compositor performs color conversion/tone mapping for HEVC HLG/PQ.
        // Merely requesting an H.264 export preset does not specify an SDR composition.
        picture.colorPrimaries = AVVideoColorPrimaries_ITU_R_709_2
        picture.colorTransferFunction = AVVideoTransferFunction_ITU_R_709_2
        picture.colorYCbCrMatrix = AVVideoYCbCrMatrix_ITU_R_709_2
        return picture
    }

    /// Last fallback: encode the complete clip to a bitrate calculated from its duration.
    /// One pending decoded sample per track keeps memory bounded and avoids starving the muxer.
    private static func encode(_ asset: AVAsset, video: AVCompositionTrack, audio: AVCompositionTrack?,
                               picture: AVVideoComposition, read: Read, budget: VideoPreparation.Encoding, to file: URL, most: Int) async throws {
        let writer = try AVAssetWriter(outputURL: file, fileType: .mp4)
        writer.metadata = []
        writer.shouldOptimizeForNetworkUse = true
        let videoInput = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: budget.width, AVVideoHeightKey: budget.height,
            AVVideoColorPropertiesKey: [AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
                AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2, AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2],
            AVVideoCompressionPropertiesKey: [AVVideoAverageBitRateKey: budget.videoBitRate,
                AVVideoProfileLevelKey: AVVideoProfileLevelH264MainAutoLevel, AVVideoAllowFrameReorderingKey: false,
                AVVideoMaxKeyFrameIntervalDurationKey: 2]
        ])
        videoInput.expectsMediaDataInRealTime = false
        guard writer.canAdd(videoInput) else { throw Failure.unsupported }
        writer.add(videoInput)
        let videoReader = try AVAssetReader(asset: asset)
        videoReader.timeRange = CMTimeRange(start: read.video.range.start, duration: read.video.range.duration)
        let videoOutput = AVAssetReaderVideoCompositionOutput(videoTracks: [video], videoSettings: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange])
        videoOutput.videoComposition = picture
        videoOutput.alwaysCopiesSampleData = false
        guard videoReader.canAdd(videoOutput) else { throw Failure.unsupported }
        videoReader.add(videoOutput)
        var readers = [videoReader], outputs: [AVAssetReaderOutput] = [videoOutput], inputs = [videoInput]
        if let audio, let original = read.audio {
            let audioInput = AVAssetWriterInput(mediaType: .audio, outputSettings: [
                AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000,
                AVNumberOfChannelsKey: min(2, read.facts.audios[0].channels), AVEncoderBitRateKey: budget.audioBitRate])
            audioInput.expectsMediaDataInRealTime = false
            guard writer.canAdd(audioInput) else { throw Failure.unsupported }
            writer.add(audioInput)
            let audioReader = try AVAssetReader(asset: asset)
            audioReader.timeRange = original.range
            let audioOutput = AVAssetReaderAudioMixOutput(audioTracks: [audio], audioSettings: [
                AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48_000,
                AVNumberOfChannelsKey: min(2, read.facts.audios[0].channels), AVLinearPCMBitDepthKey: 16,
                AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false])
            let parameters = AVMutableAudioMixInputParameters(track: audio)
            parameters.setVolume(original.volume, at: .zero)
            let mix = AVMutableAudioMix(); mix.inputParameters = [parameters]
            audioOutput.audioMix = mix
            audioOutput.alwaysCopiesSampleData = false
            guard audioReader.canAdd(audioOutput) else { throw Failure.unsupported }
            audioReader.add(audioOutput)
            readers.append(audioReader); outputs.append(audioOutput); inputs.append(audioInput)
        }
        let encoder = Encoder(readers, writer)
        var complete = false
        defer { if !complete { encoder.cancel() } }
        try await withTaskCancellationHandler(operation: {
            try Task.checkCancellation()
            guard writer.startWriting() else { throw writer.error ?? Failure.encoding }
            writer.startSession(atSourceTime: .zero)
            for reader in readers { guard reader.startReading() else { throw reader.error ?? Failure.encoding } }
            var done = Array(repeating: false, count: inputs.count)
            var progress = Date(), checkedSize = Date()
            while done.contains(false) {
                try Task.checkCancellation()
                var advanced = false
                for index in inputs.indices where !done[index] && inputs[index].isReadyForMoreMediaData {
                    if let sample = outputs[index].copyNextSampleBuffer() {
                        guard inputs[index].append(sample) else { throw writer.error ?? Failure.encoding }
                    } else {
                        guard readers[index].status == .completed else { throw readers[index].error ?? Failure.encoding }
                        inputs[index].markAsFinished(); done[index] = true
                    }
                    advanced = true
                }
                if writer.status == .failed { throw writer.error ?? Failure.encoding }
                if Date().timeIntervalSince(checkedSize) >= 1 {
                    let bytes = try FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber
                    if let bytes, bytes.int64Value > Int64(most) { throw Failure.tooLarge }
                    checkedSize = Date()
                }
                if advanced { progress = Date() }
                else {
                    guard Date().timeIntervalSince(progress) < 30 else { throw Failure.encoding }
                    try await Task.sleep(nanoseconds: 5_000_000)
                }
            }
            writer.endSession(atSourceTime: read.duration)
            await writer.finishWriting()
            try Task.checkCancellation()
            guard writer.status == .completed else { throw writer.error ?? Failure.encoding }
        }, onCancel: { encoder.cancel() })
        complete = true
    }

    private static func inspect(_ asset: AVURLAsset, at file: URL, source: Bool = false) async throws -> Read {
        // Size and duration limits apply before building a composition or starting any decoder.
        let attributes = try FileManager.default.attributesOfItem(atPath: file.path)
        guard attributes[.type] as? FileAttributeType == .typeRegular,
              let bytes = attributes[.size] as? NSNumber, bytes.int64Value > 0 else { throw Failure.unreadable }
        if source, bytes.int64Value > VideoPreparation.sourceBytes { throw Failure.sourceTooLarge }
        let duration = try await asset.load(.duration)
        let seconds = CMTimeGetSeconds(duration)
        guard seconds.isFinite, seconds > 0 else { throw Failure.unreadable }
        if source, seconds > VideoPreparation.sourceSeconds { throw Failure.sourceTooLong }
        let protected = try await asset.load(.hasProtectedContent)
        guard !protected else { throw Failure.protected }
        let tracks = try await asset.load(.tracks)
        guard tracks.count <= 32 else { throw Failure.unsupported }
        let videoTracks = tracks.filter { $0.mediaType == .video }
        let audioTracks = tracks.filter { $0.mediaType == .audio }
        guard !videoTracks.isEmpty else { throw Failure.unreadable }
        var facts = VideoPreparation.Facts(bytes: bytes.int64Value, seconds: seconds,
            extraTracks: tracks.count - videoTracks.count - audioTracks.count, protected: protected)
        let whole = CMTimeRange(start: .zero, duration: duration)
        var selectedVideo: Track?, selectedAudio: Track?
        for track in videoTracks {
            let size = try await track.load(.naturalSize)
            let characteristics = try await track.load(.mediaCharacteristics)
            let transform = try await track.load(.preferredTransform)
            let range = (try await track.load(.timeRange)).intersection(whole)
            let formats = try await track.load(.formatDescriptions)
            let codec = formats.first.map { CMFormatDescriptionGetMediaSubType($0) }
            let transformFacts = VideoPreparation.Transform(a: Double(transform.a), b: Double(transform.b),
                c: Double(transform.c), d: Double(transform.d), tx: Double(transform.tx), ty: Double(transform.ty))
            let video = VideoPreparation.Video(codec: codec == kCMVideoCodecType_H264 ? .h264 : .other,
                width: Double(size.width), height: Double(size.height), fps: Double(try await track.load(.nominalFrameRate)),
                start: CMTimeGetSeconds(range.start), seconds: CMTimeGetSeconds(range.duration), transform: transformFacts,
                ordinary: formats.count == 1 && formats.first.map { ordinary($0) } == true,
                hdr: characteristics.contains(.containsHDRVideo) || formats.contains(where: { hdr($0) }))
            facts.videos.append(video)
            if selectedVideo == nil { selectedVideo = Track(track: track, range: range, transform: transform) }
        }
        for track in audioTracks {
            let range = (try await track.load(.timeRange)).intersection(whole)
            let formats = try await track.load(.formatDescriptions)
            let basic = formats.first.flatMap { CMAudioFormatDescriptionGetStreamBasicDescription($0)?.pointee }
            facts.audios.append(VideoPreparation.Audio(codec: formats.count == 1 && basic?.mFormatID == kAudioFormatMPEG4AAC ? .aac : .other,
                channels: Int(basic?.mChannelsPerFrame ?? 0), sampleRate: basic?.mSampleRate ?? 0,
                bitRate: Double(try await track.load(.estimatedDataRate)),
                start: CMTimeGetSeconds(range.start), seconds: CMTimeGetSeconds(range.duration)))
            if selectedAudio == nil {
                let volume = try await track.load(.preferredVolume)
                #if VIDEO_FIXTURES
                if !volume.isFinite || !(0...1).contains(volume) { print("Apple video invalid gain", volume) }
                #endif
                guard volume.isFinite, (0...1).contains(volume) else { throw Failure.unsupported }
                selectedAudio = Track(track: track, range: range, transform: .identity, volume: volume)
            }
        }
        guard let selectedVideo else { throw Failure.unreadable }
        return Read(facts: facts, video: selectedVideo, audio: selectedAudio, duration: duration)
    }

    private static func ordinary(_ format: CMFormatDescription) -> Bool {
        guard CMFormatDescriptionGetMediaSubType(format) == kCMVideoCodecType_H264,
              let atoms = CMFormatDescriptionGetExtension(format, extensionKey: kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms) as? [String: Any],
              let avc = atoms["avcC"] as? Data, VideoPreparationMetadata.ordinaryAVC(avc) else { return false }
        return true
    }

    private static func hdr(_ format: CMFormatDescription) -> Bool {
        if let transfer = CMFormatDescriptionGetExtension(format, extensionKey: kCMFormatDescriptionExtension_TransferFunction) as? String {
            return transfer == kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ as String
                || transfer == kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG as String
        }
        return false
    }
}
