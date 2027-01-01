import Foundation
#if canImport(Combine)
import Combine
#endif

@MainActor final class SongCatalog: NoteObservable {
    #if canImport(Combine)
    @Published private(set) var tracks: [SongTrack] = []
    @Published private(set) var loading = false
    @Published private(set) var message: String?
    #else
    private(set) var tracks: [SongTrack] = []
    private(set) var loading = false
    private(set) var message: String?
    #endif
    private var environment: () -> NoteEnvironment = { NoteEnvironment() }
    private var ask: NoteController.Bridge = { _, _, _ in throw CancellationError() }
    private var origin: NoteEnvironment?
    private var turn = UUID()
    private var closed = false

    func configure(environment: @escaping () -> NoteEnvironment, ask: @escaping NoteController.Bridge) {
        if origin == nil { origin = environment() }
        self.environment = environment; self.ask = ask
    }

    private var readable: Bool {
        guard let origin else { return false }
        let context = environment()
        return !closed && context.readable && context.account == origin.account && context.generation == origin.generation
    }

    func search(_ text: String) async {
        guard readable, !Task.isCancelled else { return }
        let ticket = UUID(), context = environment(), words = NoteRules.trimmed(text)
        turn = ticket
        loading = true; message = nil; tracks = []
        defer { if turn == ticket { loading = false } }
        guard words.utf8.count <= 2_048 else { message = "Try a shorter search."; return }
        func current() -> Bool { readable && turn == ticket && environment().sameAccount(as: context) && !Task.isCancelled }
        do {
            let row = try await ask("story_songs", ["search": words], "")
            guard current() else { return }
            guard let lines = row["lines"] as? [String] else { throw CancellationError() }
            tracks = SongTrack.read(lines)
            loading = false
            if tracks.isEmpty { message = words.isEmpty ? "No suggested music right now." : "No music found for “\(words)”."; return }
            // Results are usable before the optional recommended start points arrive.
            guard current() else { return }
            guard let row = try? await ask("story_highlights", ["search": words], ""), current(),
                  let lines = row["lines"] as? [String] else { return }
            let points = SongTrack.highlights(lines)
            tracks = tracks.map { track in
                var track = track
                track.points = SongTimeline.points(points[track.id] ?? [], duration: track.duration)
                return track
            }
        } catch {
            if current() { message = "Couldn’t load music. Try again when you’re connected." }
        }
    }

    func cancelSearch() { turn = UUID(); loading = false }
    func close() { closed = true; cancelSearch(); tracks = [] }
}

struct SongSource: Equatable {
    let id: String
    let catalog: Bool
    let from: Int
    let duration: Int?
    let expires: Date?

    init(_ selection: SongSelection) {
        id = selection.track.id; catalog = true; from = selection.from; duration = selection.track.duration; expires = nil
    }

    init?(_ note: NoteTarget) {
        guard let from = note.from, (0...Int(UInt32.max)).contains(from), !note.id.isEmpty, !note.title.isEmpty else { return nil }
        id = note.id; catalog = false; self.from = from; duration = nil
        expires = note.at.timeIntervalSince1970 > 0 ? note.at.addingTimeInterval(86_400) : nil
    }

    var valid: Bool {
        !id.isEmpty && (0...Int(UInt32.max)).contains(from) && (!catalog || SongWire.identifier(id))
            && (duration.map { $0 > 0 && from <= max(0, $0 - SongTimeline.part) } ?? true)
    }
}

enum SongPlaybackPhase: Equatable { case paused, loading, playing, failed }
enum SongPlaybackEvent { case phase(SongPlaybackPhase), position(Int) }

@MainActor protocol SongOutput: AnyObject {
    var available: Bool { get }
    var invalidated: (() -> Void)? { get set }
    func open(_ pieces: SongPieces, source: SongSource, current: @escaping () -> Bool,
              changed: @escaping (SongPlaybackEvent) -> Void)
    func close()
}

/// One preview for both sheets. All optional autoplay and every piece share the same privacy gate.
@MainActor final class NoteSong: NoteObservable {
    #if canImport(Combine)
    @Published private(set) var phase: SongPlaybackPhase = .paused
    @Published private(set) var source: SongSource?
    @Published private(set) var position = 0
    #else
    private(set) var phase: SongPlaybackPhase = .paused
    private(set) var source: SongSource?
    private(set) var position = 0
    #endif
    private let output: SongOutput
    private var environment: () -> NoteEnvironment = { NoteEnvironment() }
    private var ask: NoteController.Bridge = { _, _, _ in throw CancellationError() }
    private var takeAudio: () -> Void = {}
    private var origin: NoteEnvironment?
    private var pieces: SongPieces?
    private var work: Task<Void, Never>?
    private var turn = UUID()
    private var automaticAttempted = false
    private let now: () -> Date

    init(output: SongOutput, now: @escaping () -> Date = Date.init) {
        self.output = output; self.now = now
        output.invalidated = { [weak self] in self?.stop() }
    }

    func configure(environment: @escaping () -> NoteEnvironment, ask: @escaping NoteController.Bridge, takeAudio: @escaping () -> Void) {
        if origin == nil { origin = environment() }
        self.environment = environment; self.ask = ask; self.takeAudio = takeAudio
    }

    private func allowed(_ source: SongSource, automatic: Bool) -> Bool {
        guard let origin else { return false }
        let context = environment()
        return source.valid && context.readable && context.account == origin.account && context.generation == origin.generation
            && !context.callActive && output.available && (source.expires.map { now() < $0 } ?? true)
            && (!automatic || !context.sparing && !context.otherAudio)
    }

    func toggle(_ source: SongSource) {
        if self.source == source && (phase == .playing || phase == .loading) { stop() }
        else { play(source) }
    }

    func play(_ source: SongSource, automatic: Bool = false) {
        if automatic {
            guard !automaticAttempted else { return }
            automaticAttempted = true
        }
        guard allowed(source, automatic: automatic) else { return }
        stop()
        let ticket = turn, context = environment()
        self.source = source; position = source.from; phase = .loading
        let current = { [weak self] in
            guard let self else { return false }
            return self.turn == ticket && self.allowed(source, automatic: automatic) && self.environment().sameAccount(as: context)
        }
        // Taking the common voice player's intent cancels an older download before ours starts.
        takeAudio()
        work = Task { [weak self] in
            guard let self else { return }
            guard current(), !Task.isCancelled else { if self.turn == ticket { self.stop() }; return }
            do {
                let pieces = try await SongPieces(current: current, fetch: { [weak self] index in
                    guard let self, current(), !Task.isCancelled else { throw CancellationError() }
                    let row = try await self.ask("story_piece", ["id": source.id, "song": source.catalog, "index": index], "")
                    guard current(), !Task.isCancelled else { throw CancellationError() }
                    return row
                })
                guard current(), !Task.isCancelled else { pieces.close(); if self.turn == ticket { self.stop() }; return }
                self.pieces = pieces
                self.output.open(pieces, source: source, current: current) { [weak self] event in
                    guard let self, self.turn == ticket else { return }
                    guard current() else { self.stop(); return }
                    switch event {
                    case .position(let value): self.position = value
                    case .phase(.failed): self.stop(); self.phase = .failed
                    case .phase(.paused): self.stop()
                    case .phase(let phase): self.phase = phase
                    }
                }
            } catch {
                guard self.turn == ticket else { return }
                let failed = current() && !Task.isCancelled
                self.stop()
                if failed { self.phase = .failed }
            }
        }
    }

    /// Also used by the host harness to wait for the first piece without a network or audio device.
    func loaded() async { await work?.value }

    func stop() {
        turn = UUID()
        work?.cancel(); work = nil
        output.close()
        pieces?.close(); pieces = nil
        phase = .paused
    }
}
