#if canImport(AVFoundation)
@preconcurrency import AVFoundation
import AudioToolbox
import Foundation

/// Generates WAVs locally, actually converts them, then reopens/decodes the AAC for playback facts.
/// AVAudioPlayer is only constructed to inspect the file; neither play nor prepareToPlay is called.
@main enum SoundNoteAudioTests {
    private struct Failed: Error {}
    private static let secret = "PRIVATE-source-audio-title"
    private static func check(_ value: Bool, _ words: String, line: Int = #line) {
        if !value { fatalError("Audio fixture failed on line \(line): \(words)") }
    }

    private static func report(_ words: String) {
        FileHandle.standardError.write(Data((words + "\n").utf8))
    }

    @MainActor static func main() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-sound-apple-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try await formats(folder)
        report("Checking original fallback and ownership")
        try await fallbackAndOwnership(folder)
        report("Checking cancellation")
        try await cancellation(folder)
        try noTemporaryFiles(folder)
        print("SoundNote AVFoundation: real mono/stereo/high-rate/low-rate/surround PCM to AAC, full decoding, player/container duration and format, waveform, metadata, Maker.file fallback, cancellation and cleanup passed; no sound was played")
    }

    /// A bounded PCM fixture writer. LIST/INFO makes source metadata loss an observable assertion.
    private static func wav(_ file: URL, seconds: Double, rate: Int, channels: Int, rightOnly: Bool = false, sparse: Bool = false) throws {
        func integer(_ value: Int, count: Int = 4) -> Data { Data((0..<count).map { UInt8(truncatingIfNeeded: value >> ($0 * 8)) }) }
        func chunk(_ name: String, _ payload: Data) -> Data {
            Data(name.utf8) + integer(payload.count) + payload + Data(repeating: 0, count: payload.count % 2)
        }
        let frames = Int(seconds * Double(rate)), byteCount = frames * channels * 2
        let format = integer(1, count: 2) + integer(channels, count: 2) + integer(rate) + integer(rate * channels * 2)
            + integer(channels * 2, count: 2) + integer(16, count: 2)
        let metadata = chunk("LIST", Data("INFO".utf8) + chunk("INAM", Data((secret + "\0").utf8)))
        let beforeData = Data("WAVE".utf8) + chunk("fmt ", format) + metadata + Data("data".utf8) + integer(byteCount)
        let header = Data("RIFF".utf8) + integer(beforeData.count + byteCount) + beforeData
        check(FileManager.default.createFile(atPath: file.path, contents: header), "create synthetic WAV")
        let handle = try FileHandle(forWritingTo: file)
        defer { try? handle.close() }
        if sparse { try handle.truncate(atOffset: UInt64(header.count + byteCount)); return }
        try handle.seekToEnd()
        var at = 0
        while at < frames {
            let count = min(SoundNote.bufferFrames, frames - at)
            var bytes = Data(count: count * channels * 2)
            bytes.withUnsafeMutableBytes { raw in
                let samples = raw.bindMemory(to: UInt16.self)
                for frame in 0..<count {
                    let time = Double(at + frame) / Double(rate)
                    // A quiet beginning and louder ending exercise actual decoded waveform timing.
                    let gain = time < seconds / 3 ? 0.05 : 0.7
                    let sample = Int16((sin(time * 2 * .pi * 440) * gain * 32_767).rounded())
                    for channel in 0..<channels {
                        samples[frame * channels + channel] = UInt16(bitPattern: rightOnly && channel == 0 ? 0 : sample).littleEndian
                    }
                }
            }
            try handle.write(contentsOf: bytes)
            at += count
        }
    }

    @MainActor private static func formats(_ folder: URL) async throws {
        for (title, rate, channels, rightOnly) in [("Mono", 48_000, 1, false), ("Stereo", 44_100, 2, true),
                                                  ("High rate", 96_000, 2, false), ("Low rate", 8_000, 1, false),
                                                  ("Surround", 48_000, 6, false)] {
            let source = folder.appendingPathComponent(title + ".wav")
            report("Checking \(title), \(rate) Hz, \(channels) channels")
            try wav(source, seconds: 1.25, rate: rate, channels: channels, rightOnly: rightOnly)
            let original = try Data(contentsOf: source)
            check(original.range(of: Data(secret.utf8)) != nil, "synthetic source contains the metadata being tested")
            let plan = SoundNote.plan(seconds: 1.25, sampleRate: Double(rate), channels: channels, most: Maker.sealedMost)!
            let made = try await Maker.file(source, encrypted: true, room: { folder.appendingPathComponent(UUID().uuidString + "." + $0) })
            check(made.voice && made.mime == "audio/mp4" && made.name == title + ".m4a", "actual Maker.file produces an encrypted voice attachment")
            let file = URL(fileURLWithPath: made.path)
            let bytes = try Data(contentsOf: file)
            check(bytes.count > 0 && bytes.count <= SoundNote.mostBytes, "the actual finalized output fits")
            check(bytes.range(of: Data(secret.utf8)) == nil, "source LIST title is not copied into the output")
            check(try Data(contentsOf: source) == original, "actual conversion retains every source byte")
            check(made.shape.first == 2 && made.shape.count > 4 && made.shape.count <= 65, "output has ceiling duration and a bounded waveform")
            check(made.shape.dropFirst().allSatisfy { (0...100).contains($0) } && made.shape.dropFirst().max() == 100, "actual PCM creates valid nonzero heights, including right-only stereo")
            check(made.shape[1] < made.shape.last!, "actual waveform preserves the quiet-to-loud envelope")
            try await playbackFacts(file, plan: plan)
            // An AAC source also goes through the same complete, newly encoded preparation.
            if channels == 1 && rate == 48_000 {
                let second = folder.appendingPathComponent("Reencoded.m4a")
                check(try await SoundNoteExport.prepare(file, to: second, most: Maker.sealedMost) != nil, "AAC input is supported too")
                try await playbackFacts(second, plan: plan)
            }
            try noTemporaryFiles(folder)
        }
        // Exercise the 64 kbps path with enough space for the M4A header. Core Audio
        // reserves tens of KB even for short clips, independently of the stream bitrate.
        let source = folder.appendingPathComponent("Rate limited.wav"), file = folder.appendingPathComponent("Rate limited.m4a")
        try wav(source, seconds: 380, rate: 48_000, channels: 2)
        let plan = SoundNote.plan(seconds: 380, sampleRate: 48_000, channels: 2, most: 3_200_000)!
        check(plan.bitRate == 64_000, "synthetic budget selects a standard lower AAC bitrate")
        check(try await SoundNoteExport.prepare(source, to: file, most: plan.mostBytes) != nil, "a real lower-bitrate export fits its smaller budget")
        check(try (FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.intValue ?? 0 <= plan.mostBytes, "the lower-bitrate MP4 container also fits")
        try await playbackFacts(file, plan: plan)
    }

    private static func playbackFacts(_ file: URL, plan: SoundNote.Plan) async throws {
        let player = try AVAudioPlayer(contentsOf: file, fileTypeHint: AVFileType.m4a.rawValue)
        report("AAC playback duration \(player.duration) seconds, \(player.numberOfChannels) channels, expected \(plan.seconds) seconds")
        check(!player.isPlaying && abs(player.duration - plan.seconds) < 0.1, "the native voice player's file initializer accepts the complete AAC duration without playback")
        check(player.numberOfChannels == plan.channels, "native playback channel count matches the output")
        let asset = AVURLAsset(url: file)
        let tracks = try await asset.load(.tracks)
        check(tracks.count == 1 && tracks[0].mediaType == .audio, "output contains one audio track and no source video/auxiliary tracks")
        let descriptions = try await tracks[0].load(.formatDescriptions)
        guard descriptions.count == 1, let format = CMAudioFormatDescriptionGetStreamBasicDescription(descriptions[0])?.pointee else { throw Failed() }
        check(format.mFormatID == kAudioFormatMPEG4AAC && format.mChannelsPerFrame == UInt32(plan.channels), "MP4 metadata states AAC and the actual channel count")
        check(format.mSampleRate == Double(plan.sampleRate), "resampling is reflected in playback metadata")
        let bitRate = try await tracks[0].load(.estimatedDataRate)
        check(bitRate > 0 && Double(bitRate) <= Double(plan.bitRate) * 1.25 + 16_000, "the actual AAC stream respects the selected bitrate")
        let metadata = try await asset.load(.metadata)
        check(!String(describing: metadata).contains(secret), "source metadata is absent from AVFoundation's view too")
        // Decode every output frame through the same file API, using a fixed buffer.
        let decoded = try AVAudioFile(forReading: file, commonFormat: .pcmFormatFloat32, interleaved: false)
        guard let buffer = AVAudioPCMBuffer(pcmFormat: decoded.processingFormat, frameCapacity: 4_096) else { throw Failed() }
        var frames: Int64 = 0
        var energy = 0.0
        while decoded.framePosition < decoded.length {
            try decoded.read(into: buffer, frameCount: min(buffer.frameCapacity, AVAudioFrameCount(clamping: decoded.length - decoded.framePosition)))
            if buffer.frameLength == 0 { break }
            frames += Int64(buffer.frameLength)
            guard let channels = buffer.floatChannelData else { throw Failed() }
            for channel in 0..<plan.channels {
                for frame in 0..<Int(buffer.frameLength) {
                    let sample = Double(channels[channel][frame])
                    check(sample.isFinite, "decoded AAC contains finite samples")
                    energy += sample * sample
                }
            }
        }
        check(frames > 0 && energy > 1 && abs(Double(frames) / decoded.processingFormat.sampleRate - plan.seconds) < 0.1,
              "the whole output decodes, has audible PCM, and was neither clipped nor stretched")
    }

    @MainActor private static func fallbackAndOwnership(_ folder: URL) async throws {
        let manager = FileManager.default
        let broken = folder.appendingPathComponent("Unsupported.mp3"), original = Data("unsupported original audio".utf8)
        try original.write(to: broken)
        let fallback = try await Maker.file(broken, encrypted: true, room: { folder.appendingPathComponent(UUID().uuidString + "." + $0) })
        check(try !fallback.voice && fallback.mime == "application/octet-stream" && fallback.name == broken.lastPathComponent
              && Data(contentsOf: URL(fileURLWithPath: fallback.path)) == original, "a real decoder failure preserves the original file and attachment kind")
        let valid = folder.appendingPathComponent("Mono.wav")
        for (encrypted, asFile) in [(true, true), (false, false)] {
            let file = try await Maker.file(valid, encrypted: encrypted, asFile: asFile, room: { folder.appendingPathComponent(UUID().uuidString + "." + $0) })
            check(try !file.voice && file.name == valid.lastPathComponent && Data(contentsOf: URL(fileURLWithPath: file.path)) == Data(contentsOf: valid), "explicit file and plain audio never transcode")
        }
        let output = folder.appendingPathComponent("Failed.m4a")
        check(try await SoundNoteExport.prepare(valid, to: output, most: 1) == nil && !manager.fileExists(atPath: output.path), "insufficient bitrate budget has no output")
        let tiny = folder.appendingPathComponent("Tiny.wav")
        try wav(tiny, seconds: 0.01, rate: 48_000, channels: 1)
        check(SoundNote.plan(seconds: 0.01, sampleRate: 48_000, channels: 1, most: 128)?.bitRate == 96_000, "the tiny fixture passes preflight with a standard encoder bitrate")
        check(try await SoundNoteExport.prepare(tiny, to: output, most: 128) == nil && !manager.fileExists(atPath: output.path), "actual container overhead over budget discards the complete temporary output")
        let long = folder.appendingPathComponent("Overlong.wav")
        try wav(long, seconds: SoundNote.maximumSeconds + 1, rate: 8_000, channels: 1, sparse: true)
        check(try await SoundNoteExport.prepare(long, to: output, most: Maker.sealedMost) == nil && !manager.fileExists(atPath: output.path), "overlong source is refused before decoding or allocating an envelope")
        let empty = folder.appendingPathComponent("Empty.wav")
        try Data().write(to: empty)
        check(try await SoundNoteExport.prepare(empty, to: output, most: Maker.sealedMost) == nil, "an empty file cannot become a voice message")
        let sentinel = Data("existing output must survive".utf8)
        try sentinel.write(to: output)
        check(try await SoundNoteExport.prepare(valid, to: output, most: Maker.sealedMost) == nil && Data(contentsOf: output) == sentinel, "an existing output is neither overwritten nor cleaned away")
        let alias = folder.appendingPathComponent("SourceAlias.m4a")
        try manager.createSymbolicLink(at: alias, withDestinationURL: valid)
        check(try await SoundNoteExport.prepare(valid, to: alias, most: Maker.sealedMost) == nil && manager.fileExists(atPath: alias.path), "a destination symlink cannot overwrite or delete the source")
        try noTemporaryFiles(folder)
    }

    @MainActor private static func cancellation(_ folder: URL) async throws {
        let manager = FileManager.default
        let source = folder.appendingPathComponent("Cancel.wav"), output = folder.appendingPathComponent("Cancelled.m4a")
        try wav(source, seconds: 90, rate: 48_000, channels: 2)
        let before = try manager.attributesOfItem(atPath: source.path)[.size] as? NSNumber
        let cancelled = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await SoundNoteExport.prepare(source, to: output, most: Maker.sealedMost)
        }
        do { _ = try await cancelled.value; preconditionFailure("pre-cancelled preparation was accepted") } catch is CancellationError {}
        check(!manager.fileExists(atPath: output.path), "pre-cancelled preparation writes no output")
        let running = Task { try await SoundNoteExport.prepare(source, to: output, most: Maker.sealedMost) }
        var observed = false
        for _ in 0..<2_500 {
            if try manager.contentsOfDirectory(atPath: folder.path).contains(where: { $0.hasPrefix(".sound-note-") }) { observed = true; break }
            try await Task.sleep(nanoseconds: 2_000_000)
        }
        running.cancel()
        do { _ = try await running.value; preconditionFailure("in-flight cancellation returned a sendable attachment") } catch is CancellationError {}
        check(observed, "cancellation fixture reached actual conversion")
        check(!manager.fileExists(atPath: output.path), "cancelling the worker removes any completed or partial output")
        check(try manager.attributesOfItem(atPath: source.path)[.size] as? NSNumber == before, "cancellation retains the source")
        try noTemporaryFiles(folder)
    }

    private static func noTemporaryFiles(_ folder: URL) throws {
        check(try !FileManager.default.contentsOfDirectory(atPath: folder.path).contains(where: { $0.hasPrefix(".sound-note-") }), "no conversion workspace leaks after completion or failure")
    }
}
#endif
