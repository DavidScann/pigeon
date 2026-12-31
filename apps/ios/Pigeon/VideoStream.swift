import AVFoundation
import UniformTypeIdentifiers

/// Resource callbacks are installed on the main queue. The bridge does the fetch off that queue.
@MainActor final class VideoStream: NSObject, @preconcurrency AVAssetResourceLoaderDelegate {
    private let pieces: VideoPieces
    private var reads: [ObjectIdentifier: Task<Void, Never>] = [:]
    private var observation: NSKeyValueObservation?
    private var failed: (() -> Void)?
    private let current: () -> Bool

    private init(_ pieces: VideoPieces, current: @escaping () -> Bool) {
        self.pieces = pieces; self.current = current
    }

    static func open(_ message: Message, media: Media) async -> VideoStream? {
        guard message.kind == .video, !message.unsent, media.here(message) == nil,
              let model = media.model, !model.demo, let session = model.session else { return nil }
        let generation = model.accountGeneration
        let current = { [weak model] in
            guard let model else { return false }
            return !model.hidden && model.isCurrentAccount(generation) && model.session == session
        }
        guard let facts = await media.facts(message), current(), !Task.isCancelled,
              let token = facts.encrypted ? 0 : facts.parts.first?.token else { return nil }
        guard let pieces = try? await VideoPieces(fetch: { [weak model] index in
            guard let model, current() else { throw CancellationError() }
            let row = try await model.ask("video_piece", ["message": message.id, "token": token, "index": index], in: message.thread, slow: true)
            guard current() else { throw CancellationError() }
            return row
        }), current(), !Task.isCancelled else { return nil }
        return VideoStream(pieces, current: current)
    }

    func player(onFailure: @escaping () -> Void) -> AVPlayer {
        failed = onFailure
        let asset = AVURLAsset(url: URL(string: "pigeon-video://local/movie.mp4")!)
        asset.resourceLoader.setDelegate(self, queue: .main)
        let item = AVPlayerItem(asset: asset)
        observation = item.observe(\.status, options: [.new]) { [weak self] item, _ in
            if item.status == .failed { Task { @MainActor in self?.fallback() } }
        }
        return AVPlayer(playerItem: item)
    }

    private func fallback() {
        guard let failed, current() else { return }
        close()
        failed()
    }

    func close() {
        failed = nil; observation = nil
        for read in reads.values { read.cancel() }
        reads.removeAll()
        pieces.close()
    }

    func resourceLoader(_ loader: AVAssetResourceLoader, didCancel request: AVAssetResourceLoadingRequest) {
        reads.removeValue(forKey: ObjectIdentifier(request))?.cancel()
    }

    func resourceLoader(_ loader: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest) -> Bool {
        guard current(), failed != nil else { return false }
        if let info = request.contentInformationRequest {
            info.contentType = UTType.mpeg4Movie.identifier
            info.contentLength = Int64(pieces.total)
            info.isByteRangeAccessSupported = true
        }
        guard let wanted = request.dataRequest else { request.finishLoading(); return true }
        let id = ObjectIdentifier(request)
        reads[id] = Task { [weak self] in
            guard let self else { return }
            defer { self.reads[id] = nil }
            do {
                let start = Int(wanted.requestedOffset), total = self.pieces.total
                guard (0...total).contains(start), wanted.requestedLength >= 0 else { throw VideoPieces.Failure.invalid }
                let end = wanted.requestsAllDataToEndOfResource ? total : start + min(wanted.requestedLength, total - start)
                var offset = max(start, Int(wanted.currentOffset))
                while offset < end {
                    let bytes = try await self.pieces.read(at: offset, count: end - offset)
                    guard !request.isCancelled, self.current(), !Task.isCancelled else { throw CancellationError() }
                    wanted.respond(with: bytes)
                    offset += bytes.count
                }
                if !request.isCancelled { request.finishLoading() }
            } catch {
                if !request.isCancelled { request.finishLoading(with: error) }
                if !Task.isCancelled && !request.isCancelled { self.fallback() }
            }
        }
        return true
    }
}
