@preconcurrency import AVFoundation
import AudioToolbox

/// Outputs are newly muxed from selected tracks with empty metadata, then reopened.
/// Passthrough also requires the strict container scrub; unfamiliar layouts fall back to presets.
enum VideoPreparationExport {
    private struct Failed: Error {}
    private struct Track {
        let track: AVAssetTrack; let range: CMTimeRange; let transform: CGAffineTransform
        var volume: Float = 1
    }
    private struct Read { let facts: VideoPreparation.Facts; let video: Track; let audio: Track?; let duration: CMTime }
    private final class Export: @unchecked Sendable {
        let session: AVAssetExportSession
        init(_ session: AVAssetExportSession) { self.session = session }
    }

    static func prepare(_ source: URL, to file: URL, most: Int) async throws {
        // Cleanup must never touch the picked source, even if a caller accidentally reuses its path.
        guard source.resolvingSymlinksInPath().standardizedFileURL != file.resolvingSymlinksInPath().standardizedFileURL,
              most > 0 else { throw Failed() }
        var kept = false
        defer { if !kept { try? FileManager.default.removeItem(at: file) } }
        try Task.checkCancellation()
        let read = try await inspect(AVURLAsset(url: source), at: source)
        guard !read.facts.protected else { throw Failed() }
        let composition = AVMutableComposition()
        func insert(_ source: Track, type: AVMediaType) throws {
            guard let track = composition.addMutableTrack(withMediaType: type, preferredTrackID: kCMPersistentTrackID_Invalid) else { throw Failed() }
            try track.insertTimeRange(source.range, of: source.track, at: source.range.start)
            // Only numeric playback properties are retained, never source metadata or track associations.
            track.preferredTransform = source.transform
            if type == .audio { track.preferredVolume = source.volume }
            track.languageCode = "und"
            track.extendedLanguageTag = nil
        }
        try insert(read.video, type: .video)
        if let audio = read.audio { try insert(audio, type: .audio) }
        let made = try await VideoPreparation.run(read.facts, most: most, discard: {
            try? FileManager.default.removeItem(at: file)
        }, attempt: { attempt in
            let preset: String
            switch attempt {
            case .remux: preset = AVAssetExportPresetPassthrough
            case .export720: preset = AVAssetExportPreset1280x720
            case .export540: preset = AVAssetExportPreset960x540
            case .export480: preset = AVAssetExportPreset640x480
            }
            guard let session = AVAssetExportSession(asset: composition, presetName: preset),
                  session.supportedFileTypes.contains(.mp4) else { return nil }
            session.outputURL = file
            session.outputFileType = .mp4
            session.timeRange = CMTimeRange(start: .zero, duration: read.duration)
            session.fileLengthLimit = Int64(most)
            session.shouldOptimizeForNetworkUse = true
            session.metadata = []
            session.metadataItemFilter = .forSharing()
            let export = Export(session)
            await withTaskCancellationHandler(operation: {
                await session.export()
            }, onCancel: { export.session.cancelExport() })
            try Task.checkCancellation()
            guard session.status == .completed else { return nil }
            if attempt == .remux {
                guard try VideoPreparationMetadata.clean(file, most: most) else { return nil }
            }
            return try await inspect(AVURLAsset(url: file), at: file).facts
        })
        guard made != nil else { throw Failed() }
        kept = true
    }

    private static func inspect(_ asset: AVURLAsset, at file: URL) async throws -> Read {
        let duration = try await asset.load(.duration)
        let seconds = CMTimeGetSeconds(duration)
        guard seconds.isFinite, seconds > 0 else { throw Failed() }
        let tracks = try await asset.load(.tracks)
        guard tracks.count <= 32 else { throw Failed() }
        let videoTracks = tracks.filter { $0.mediaType == .video }
        let audioTracks = tracks.filter { $0.mediaType == .audio }
        guard !videoTracks.isEmpty else { throw Failed() }
        let attributes = try FileManager.default.attributesOfItem(atPath: file.path)
        guard attributes[.type] as? FileAttributeType == .typeRegular,
              let bytes = attributes[.size] as? NSNumber, bytes.int64Value > 0 else { throw Failed() }
        var facts = VideoPreparation.Facts(bytes: bytes.int64Value, seconds: seconds,
            extraTracks: tracks.count - videoTracks.count - audioTracks.count,
            protected: try await asset.load(.hasProtectedContent))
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
            let basic = formats.count == 1 ? formats.first.flatMap { CMAudioFormatDescriptionGetStreamBasicDescription($0)?.pointee } : nil
            facts.audios.append(VideoPreparation.Audio(codec: basic?.mFormatID == kAudioFormatMPEG4AAC ? .aac : .other,
                channels: Int(basic?.mChannelsPerFrame ?? 0), sampleRate: basic?.mSampleRate ?? 0,
                bitRate: Double(try await track.load(.estimatedDataRate)),
                start: CMTimeGetSeconds(range.start), seconds: CMTimeGetSeconds(range.duration)))
            if selectedAudio == nil {
                let volume = try await track.load(.preferredVolume)
                guard volume.isFinite, (0...1).contains(volume) else { throw Failed() }
                selectedAudio = Track(track: track, range: range, transform: .identity, volume: volume)
            }
        }
        guard let selectedVideo else { throw Failed() }
        return Read(facts: facts, video: selectedVideo, audio: selectedAudio, duration: duration)
    }

    private static func ordinary(_ format: CMFormatDescription) -> Bool {
        guard CMFormatDescriptionGetMediaSubType(format) == kCMVideoCodecType_H264,
              let atoms = CMFormatDescriptionGetExtension(format, extensionKey: kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms) as? [String: Any],
              let avc = atoms["avcC"] as? Data, VideoPreparationMetadata.ordinaryAVC(avc) else { return false }
        return true
    }

    private static func hdr(_ format: CMFormatDescription) -> Bool {
        // Do not pass through HDR merely because it uses an AVC sample entry.
        if let transfer = CMFormatDescriptionGetExtension(format, extensionKey: kCMFormatDescriptionExtension_TransferFunction) as? String {
            return transfer == kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ as String
                || transfer == kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG as String
        }
        return false
    }
}
