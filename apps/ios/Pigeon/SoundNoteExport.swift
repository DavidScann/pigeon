@preconcurrency import AVFoundation
import AudioToolbox
import Foundation
import os

/// File decoding and AAC encoding only: no player, engine, microphone or audio-session ownership.
enum SoundNoteExport {
    private struct Failed: Error {
        let line: Int
        init(line: Int = #line) { self.line = line }
    }
    private struct InputStatus: Sendable {
        var frames: Int64 = 0
        var failure: Error?
    }

    /// Nil keeps the picked file's original bytes and name. Cancellation must never take that fallback.
    static func prepare(_ source: URL, to file: URL, most: Int) async throws -> [Int]? {
        try Task.checkCancellation()
        let work = Task.detached(priority: .userInitiated) { () throws -> [Int]? in
            do { return try convert(source, to: file, most: most) }
            catch is CancellationError { throw CancellationError() }
            catch {
                #if SOUND_NOTE_APPLE_TESTS
                FileHandle.standardError.write(Data("Audio fixture used file fallback: \(error)\n".utf8))
                #endif
                try Task.checkCancellation()
                return nil
            }
        }
        return try await withTaskCancellationHandler(operation: {
            let shape = try await work.value
            do { try Task.checkCancellation() }
            catch {
                // The worker may have completed just as its caller was cancelled.
                if shape != nil { try? FileManager.default.removeItem(at: file) }
                throw error
            }
            return shape
        }, onCancel: { work.cancel() })
    }

    private static func convert(_ source: URL, to file: URL, most: Int) throws -> [Int] {
        try Task.checkCancellation()
        let manager = FileManager.default
        guard source.isFileURL, file.isFileURL, file.pathExtension.lowercased() == "m4a",
              source.resolvingSymlinksInPath().standardizedFileURL != file.resolvingSymlinksInPath().standardizedFileURL,
              !manager.fileExists(atPath: file.path),
              let attributes = try? manager.attributesOfItem(atPath: source.path),
              attributes[.type] as? FileAttributeType == .typeRegular,
              (attributes[.size] as? NSNumber)?.int64Value ?? 0 > 0 else { throw Failed() }
        let input: AVAudioFile
        do { input = try AVAudioFile(forReading: source, commonFormat: .pcmFormatFloat32, interleaved: false) }
        catch { throw Failed() }
        let format = input.processingFormat
        guard let plan = SoundNote.plan(seconds: Double(input.length) / format.sampleRate, sampleRate: format.sampleRate,
                                        channels: Int(format.channelCount), most: most),
              let pcm = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(plan.sampleRate),
                                      channels: AVAudioChannelCount(plan.channels), interleaved: false) else { throw Failed() }
        // A WAV with more than two channels can have no speaker layout. Core Audio can
        // produce silence when asked to choose a mono channel from such a layout.
        let sourceFormat = format.channelCount > 2
            ? AVAudioFormat(standardFormatWithSampleRate: format.sampleRate, channels: 1) : format
        guard let sourceFormat, let converter = AVAudioConverter(from: sourceFormat, to: pcm) else { throw Failed() }
        try Task.checkCancellation()
        // Only our unique temporary directory is ever cleaned up. An existing destination, symlink,
        // or accidental source alias cannot be overwritten or deleted, even on failure.
        let directory = file.deletingLastPathComponent().appendingPathComponent(".sound-note-" + UUID().uuidString, isDirectory: true)
        try manager.createDirectory(at: directory, withIntermediateDirectories: false)
        var ownsFile = false, retained = false
        defer {
            try? manager.removeItem(at: directory)
            if ownsFile && !retained { try? manager.removeItem(at: file) }
        }
        let temporary = directory.appendingPathComponent("Audio.m4a")
        var shape = try encode(input, converter: converter, pcm: pcm, plan: plan, to: temporary)
        try Task.checkCancellation()
        // Reopen only after AVAudioFile has closed and finalized the AAC packet table and MP4 header.
        let output: AVAudioFile
        do { output = try AVAudioFile(forReading: temporary) }
        catch { throw Failed() }
        let seconds = Double(output.length) / output.processingFormat.sampleRate
        let bytes = (try manager.attributesOfItem(atPath: temporary.path)[.size] as? NSNumber)?.intValue ?? 0
        #if SOUND_NOTE_APPLE_TESTS
        FileHandle.standardError.write(Data("Final audio \(seconds)s, \(bytes) bytes at requested \(plan.bitRate) bps, budget \(plan.mostBytes)\n".utf8))
        #endif
        guard output.fileFormat.streamDescription.pointee.mFormatID == kAudioFormatMPEG4AAC,
              output.processingFormat.channelCount == AVAudioChannelCount(plan.channels),
              output.processingFormat.sampleRate == Double(plan.sampleRate),
              SoundNote.accepts(seconds: seconds, bytes: bytes, plan: plan), shape.count > 1 else { throw Failed() }
        shape[0] = Int(seconds.rounded(.up))
        try Task.checkCancellation()
        try manager.moveItem(at: temporary, to: file)
        ownsFile = true
        try Task.checkCancellation()
        retained = true
        return shape
    }

    private static func encode(_ input: AVAudioFile, converter: AVAudioConverter, pcm: AVAudioFormat,
                               plan: SoundNote.Plan, to file: URL) throws -> [Int] {
        let capacity = AVAudioFrameCount(SoundNote.bufferFrames)
        guard let read = AVAudioPCMBuffer(pcmFormat: input.processingFormat, frameCapacity: capacity),
              let made = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: capacity) else { throw Failed() }
        let channels = Int(input.processingFormat.channelCount)
        let mono = channels > 2 ? AVAudioPCMBuffer(pcmFormat: converter.inputFormat, frameCapacity: capacity) : nil
        guard channels <= 2 || mono != nil else { throw Failed() }
        var writer: AVAudioFile?
        do {
            writer = try AVAudioFile(forWriting: file, settings: [
                AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: Double(plan.sampleRate),
                AVNumberOfChannelsKey: plan.channels, AVEncoderBitRateKey: plan.bitRate
            ], commonFormat: .pcmFormatFloat32, interleaved: false)
        } catch { throw Failed() }
        defer { converter.reset() }
        var shape = SoundNote.Shape(sampleRate: plan.sampleRate)
        // AVAudioConverter's input block is Sendable. Publish its results once per buffer.
        let reads = OSAllocatedUnfairLock(initialState: InputStatus())
        var writtenFrames: Int64 = 0
        var dry = 0
        var ended = false
        while !ended {
            // Core Audio and Foundation temporaries must be released after every PCM chunk.
            try autoreleasepool {
                try Task.checkCancellation()
                made.frameLength = 0
                var error: NSError?
                let status = converter.convert(to: made, error: &error) { requested, state in
                    do {
                        try Task.checkCancellation()
                        guard requested > 0 else { throw Failed() }
                        let remaining = input.length - input.framePosition
                        guard remaining > 0 else { state.pointee = .endOfStream; return nil }
                        let wanted = min(capacity, requested, AVAudioFrameCount(clamping: remaining))
                        do { try input.read(into: read, frameCount: wanted) }
                        catch { throw Failed() }
                        let count = Int64(read.frameLength)
                        reads.withLock { $0.frames += count }
                        state.pointee = read.frameLength == 0 ? .endOfStream : .haveData
                        guard read.frameLength > 0 else { return nil }
                        guard let mono else { return read }
                        guard let original = read.floatChannelData, let mixed = mono.floatChannelData else { throw Failed() }
                        mono.frameLength = read.frameLength
                        for index in 0..<Int(read.frameLength) {
                            var value: Float = 0
                            for channel in 0..<channels { value += original[channel][index] }
                            mixed[0][index] = value / Float(channels)
                        }
                        return mono
                    } catch {
                        reads.withLock { $0.failure = error }
                        state.pointee = .endOfStream
                        return nil
                    }
                }
                if let failure = reads.withLock({ $0.failure }) { throw failure }
                try Task.checkCancellation()
                if status == .error {
                    if let error { throw error }
                    throw Failed()
                }
                if made.frameLength > 0 {
                    guard let channels = made.floatChannelData else { throw Failed() }
                    for frame in 0..<Int(made.frameLength) {
                        // The louder channel represents stereo without cancelling opposite-phase audio.
                        var loudest: Float = 0
                        for channel in 0..<plan.channels {
                            let sample = channels[channel][frame]
                            guard sample.isFinite else { throw Failed() }
                            loudest = max(loudest, abs(sample))
                        }
                        guard shape.add(loudest) else { throw Failed() }
                    }
                    writtenFrames += Int64(made.frameLength)
                    guard Double(writtenFrames) / Double(plan.sampleRate) <= plan.seconds + SoundNote.timeTolerance else { throw Failed() }
                    do { try writer!.write(from: made) }
                    catch { throw Failed() }
                    let size = (try FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.intValue ?? 0
                    // AudioFile can reserve a whole block before it finalizes the container.
                    // Bound working space separately and check the exact byte cap after close.
                    guard size <= plan.mostBytes + 256 * 1024 else { throw Failed() }
                    dry = 0
                } else {
                    dry += 1
                    guard dry <= 8 else { throw Failed() }
                }
                switch status {
                case .endOfStream: ended = true
                case .haveData, .inputRanDry: break
                case .error: throw Failed()
                @unknown default: throw Failed()
                }
            }
        }
        let readFrames = reads.withLock { $0.frames }
        guard readFrames > 0, writtenFrames > 0,
              abs(Double(readFrames - input.length) / input.processingFormat.sampleRate) <= SoundNote.timeTolerance else { throw Failed() }
        // iOS 16 finalizes AVAudioFile at release; its newer close() API is deliberately unnecessary.
        writer = nil
        return shape.finished()
    }
}
