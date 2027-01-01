import Foundation

// Synthetic catalog text, byte buffers and output only. This harness never opens audio or a network.
@main @MainActor struct SongBehaviorTests {
    private static var checks = 0
    private static let now = Date(timeIntervalSince1970: 1_800_000_000)

    private static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: UInt = #line) {
        checks += 1
        if !value() { fatalError("Song behavior line \(line): \(message)") }
    }

    @MainActor private final class Output: SongOutput {
        var available = true
        var invalidated: (() -> Void)?
        var opens = 0
        var source: SongSource?
        var pieces: SongPieces?
        var changed: ((SongPlaybackEvent) -> Void)?
        var current: (() -> Bool)?
        func open(_ pieces: SongPieces, source: SongSource, current: @escaping () -> Bool, changed: @escaping (SongPlaybackEvent) -> Void) {
            opens += 1; self.source = source; self.pieces = pieces; self.changed = changed; self.current = current
            changed(.phase(.playing))
        }
        func close() { source = nil; pieces = nil; changed = nil; current = nil }
    }

    private struct Request { let operation: String; let fields: [String: Any] }
    @MainActor private final class Fixture {
        var environment = NoteEnvironment(enabled: true, online: true, account: "111", session: 7, sendingAllowed: true, generation: 5, sparing: false)
        var requests: [Request] = []
        var songs = ["77\t90000\tSuggested\tSynthetic song\tSynthetic artist", "88\t20000\t\tSynthetic short song\t"]
        var points = ["77\t12500,72000,12500"]
        var outcome: [String: Any] = ["done": 0]
        var intercept: ((Request) async throws -> [String: Any])?
        var takes = 0
        let output = Output()

        func ask(_ operation: String, _ fields: [String: Any], _ thread: String) async throws -> [String: Any] {
            expect(thread.isEmpty, "music reads and posting never invent a direct chat")
            let request = Request(operation: operation, fields: fields)
            requests.append(request)
            if let intercept { return try await intercept(request) }
            return answer(request)
        }
        func answer(_ request: Request) -> [String: Any] {
            switch request.operation {
            case "story_songs": return ["lines": songs]
            case "story_highlights": return ["lines": points]
            case "note_audience": return ["audience": "CUSTOM"]
            case "story_piece": return SongBehaviorTests.frame(index: request.fields["index"] as! Int)
            default: return outcome
            }
        }
        func catalog() -> SongCatalog {
            let catalog = SongCatalog()
            catalog.configure(environment: { self.environment }, ask: ask)
            return catalog
        }
        func music() -> NoteSong {
            let music = NoteSong(output: output, now: { SongBehaviorTests.now })
            music.configure(environment: { self.environment }, ask: ask, takeAudio: { self.takes += 1 })
            return music
        }
        func note(_ target: NoteTarget? = nil) -> NoteController {
            let note = NoteController(target: target, now: { SongBehaviorTests.now })
            note.configure(environment: { self.environment }, ask: ask)
            return note
        }
        func count(_ operation: String) -> Int { requests.filter { $0.operation == operation }.count }
    }

    static func main() async throws {
        parsing()
        await catalog()
        await catalogRaces()
        await publication()
        await playback()
        await playbackRaces()
        try await pieces()
        try await pieceRaces()
        print("SongBehaviorTests: \(checks) checks passed (synthetic bridge and output; no audio/network).")
    }

    private static var track: SongTrack { SongTrack(id: "77", duration: 90_000, section: "Suggested", title: "Synthetic song", artist: "Synthetic artist") }
    private static var selected: SongSelection { SongSelection(track: track, from: 12_500) }
    private static var received: NoteTarget {
        NoteTarget(id: "c3ludGhldGljLW5vdGU=", person: "222", name: "Synthetic friend", text: "A thought",
                   title: "Synthetic song", artist: "Synthetic artist", at: now.addingTimeInterval(-300), answer: true, from: 12_500)
    }
    private static func frame(index: Int, total: Int = 65_539) -> [String: Any] {
        let length = max(0, min(SongPieces.size, total - index * SongPieces.size))
        return ["total": total, "size": SongPieces.size, "bytes": Data(repeating: UInt8(index % 255), count: length).base64EncodedString()]
    }

    private static func parsing() {
        let songs = SongTrack.read(["77\t90000\tSuggested\tSynthetic song\tSynthetic artist",
                                    "77\t90000\tDuplicate\tSecond name\t", "78\t20000\t\tShort\t",
                                    "79\t-1\t\tInvalid\t", "80\t4294967295\t\tToo long for Android\t",
                                    "81\t0\t\tZero\t", "id\t1000\t\tNon-numeric\t", "82\t1000\t\t\t", "broken"])
        expect(songs.count == 2 && songs.map(\.id) == ["77", "78"], "invalid catalog rows and duplicate IDs are skipped")
        expect(songs[0].section == "Suggested" && songs[0].title == "Synthetic song", "catalog metadata is kept")
        expect(songs[1].latest == 0 && SongSelection(track: songs[1], from: 500).from == 0, "a short song has one fitting clip")
        expect(SongTimeline.start(-1, duration: 90_000) == 0 && SongTimeline.start(Int.max, duration: 90_000) == 60_000, "clip starts are bounded")
        expect(SongTimeline.points([12_500, 80_000, 60_000, 12_500, -1], duration: 90_000) == [12_500, 60_000, 0], "recommended points fit, keep order and appear once")
        expect(SongTimeline.clock(65_999) == "1:05" && SongTimeline.range(selected) == "0:12 – 0:42", "clip times match Android's clocks")
        let points = SongTrack.highlights(["77\t1,4000", "78\t-1", "79\t1,wrong", "80\t4294967296", "bad"])
        expect(points == ["77": [1, 4_000]], "a malformed recommendation does not affect the catalog")
        expect(NoteRules.valid("", withSong: true) && !NoteRules.valid(""), "music-only notes are supported")
        expect(!NoteRules.valid("x\ty", withSong: true), "music cannot bypass the note text rules")
        expect(SongSource(received)?.from == 12_500 && SongSource(received)?.catalog == false, "received notes route by story with their original start")
        var malformed = received; malformed.from = -1
        expect(SongSource(malformed) == nil, "invalid note offsets do not request audio")
        malformed.from = nil
        expect(SongSource(malformed) == nil, "text-only notes have no audio source")
        expect(SongWire.integer(true) == nil && SongWire.integer(1.5) == nil && SongWire.integer("3") == nil, "booleans, fractional and string lengths are not integers")
        expect(SongWire.integer(UInt32.max) == Int(UInt32.max) && SongWire.integer(-1) == nil, "wire integers are unsigned 32-bit")
    }

    private static func catalog() async {
        let fixture = Fixture()
        let actual = fixture.catalog()
        await actual.search("  Synthetic  ")
        expect(fixture.requests.map(\.operation) == ["story_songs", "story_highlights"], "search uses only Android's catalog and optional highlight reads")
        expect(fixture.requests.first?.fields["search"] as? String == "Synthetic", "search words are trimmed")
        expect(actual.tracks.first?.points == [12_500, 60_000] && !actual.loading, "recommended parts are clamped without blocking the list")
        expect(fixture.output.opens == 0 && fixture.count("story_piece") == 0, "browsing does not fetch or play music")
        fixture.environment.sparing = true
        await actual.search("")
        expect(fixture.requests[2].fields["search"] as? String == "", "data saver still allows explicitly opened suggestions")
        fixture.songs = []
        await actual.search("Missing")
        expect(actual.tracks.isEmpty && actual.message?.contains("No music found") == true, "empty search is distinct from failure")
        let oldCount = fixture.requests.count
        await actual.search(String(repeating: "x", count: 2_049))
        expect(fixture.requests.count == oldCount && actual.message?.contains("shorter") == true, "oversized searches stay local")
        fixture.intercept = { _ in throw SongPieces.Failure.invalid }
        await actual.search("Failure")
        expect(actual.message?.contains("Couldn’t load") == true && !actual.loading, "catalog failure has an explicit retry state")
    }

    private static func catalogRaces() async {
        for mode in 0..<7 {
            let fixture = Fixture(), catalog: SongCatalog
            catalog = fixture.catalog()
            fixture.intercept = { request in
                switch mode {
                case 0: fixture.environment.account = "333"
                case 1: fixture.environment.generation += 1
                case 2: fixture.environment.session = 9
                case 3: fixture.environment.enabled = false
                case 4: fixture.environment.foreground = false
                case 5: catalog.cancelSearch()
                default: catalog.close()
                }
                return fixture.answer(request)
            }
            await catalog.search("Old")
            expect(catalog.tracks.isEmpty && fixture.count("story_highlights") == 0, "late catalog results cannot cross privacy/session/cancellation boundaries: \(mode)")
        }
        let fixture = Fixture()
        let latest = fixture.catalog()
        fixture.intercept = { request in
            if request.operation == "story_songs", request.fields["search"] as? String == "Old" {
                await latest.search("New")
                return ["lines": ["99\t90000\t\tOld result\t"]]
            }
            return fixture.answer(request)
        }
        await latest.search("Old")
        expect(latest.tracks.map(\.id) == ["77", "88"], "a slower old search cannot overwrite a newer search")
        fixture.environment.enabled = false
        let count = fixture.requests.count
        await latest.search("Disabled")
        expect(fixture.requests.count == count, "disabled stories issue no catalog reads")
    }

    private static func publication() async {
        let fixture = Fixture(), note: NoteController
        note = fixture.note()
        await note.prepare()
        note.text("  Synthetic thought  "); note.select(selected)
        expect(fixture.count("new_note") == 0 && note.state.song == selected, "choosing and previewing never publish")
        await note.share()
        let request = fixture.requests.last!
        expect(request.operation == "new_note" && request.fields.count == 4, "explicit Post adds just the song and clip fields")
        expect(request.fields["text"] as? String == "Synthetic thought" && request.fields["audience"] as? String == "CUSTOM", "music preserves text and the existing custom audience")
        expect(request.fields["song"] as? String == "77" && request.fields["from"] as? Int == 12_500, "exact catalog ID and millisecond offset are posted")
        await note.share()
        expect(fixture.count("new_note") == 1, "confirmed musical notes cannot double post")
        for outcome in [0, 1, 2] {
            let fixture = Fixture(), note: NoteController
            fixture.outcome = ["done": outcome]; note = fixture.note()
            await note.prepare(); note.select(selected)
            expect(note.canShare, "a chosen song permits a music-only note")
            await note.share()
            expect(fixture.requests.last?.fields["text"] as? String == "", "music-only sends no invented caption")
            expect(note.state.song == selected, "all outcomes retain the chosen clip")
            if outcome == 1 { expect(note.canShare, "definite refusal lets the user edit and retry") }
            if outcome == 2 {
                note.removeSong(); await note.share()
                expect(note.state.unconfirmed == .share && note.state.song == selected && fixture.count("new_note") == 1, "unknown musical posts stay frozen and are not retried")
            }
        }
        let removedFixture = Fixture(), removed = removedFixture.note()
        await removed.prepare(); removed.select(selected); removed.removeSong()
        expect(!removed.canShare, "removing the only content disables Post")
        removed.text("Plain note"); await removed.share()
        expect(removedFixture.requests.last?.fields.count == 2, "removing music preserves legacy text-only publication")
        for mode in 0..<4 {
            let fixture = Fixture(), note = fixture.note()
            await note.prepare(); note.select(selected)
            switch mode { case 0: fixture.environment.sendingAllowed = false; case 1: fixture.environment.generation += 1; case 2: note.close(); default: fixture.environment.foreground = false }
            await note.share()
            expect(fixture.count("new_note") == 0, "musical Post respects sending/account/dismissal/background gates: \(mode)")
        }
        let off = Fixture(); off.environment.sendingAllowed = false
        let other = off.note(received), ownTarget = NoteTarget(id: "owned", person: "111", name: "Self", text: "A note", title: "", artist: "", at: now, answer: true)
        await other.prepare(); other.reply("Hello"); await other.sendReply(); await off.note(ownTarget).delete()
        expect(off.count("activity") == 0 && off.count("story_seen") == 0 && off.count("story_reply") == 0 && off.count("delete_story") == 0, "Allow sending also protects receipts, reply and deletion")
        let closedFixture = Fixture(), closed = closedFixture.note()
        await closed.prepare(); closed.select(selected)
        let cancelled = Task { await closed.share() }; cancelled.cancel(); await cancelled.value
        expect(closedFixture.count("new_note") == 0, "cancellation before handover never publishes")
    }

    private static func playback() async {
        for mode in 0..<8 {
            let fixture = Fixture()
            switch mode {
            case 0: fixture.environment.enabled = false
            case 1: fixture.environment.online = false
            case 2: fixture.environment.account = nil
            case 3: fixture.environment.session = nil
            case 4: fixture.environment.foreground = false
            case 5: fixture.environment.callActive = true
            case 6: fixture.output.available = false
            default: fixture.environment.generation += 1
            }
            let music = fixture.music()
            if mode == 7 { fixture.environment.generation += 1 }
            music.play(SongSource(selected)); await music.loaded()
            expect(fixture.requests.isEmpty && fixture.output.opens == 0 && fixture.takes == 0, "disallowed playback never reads audio or takes the audio session: \(mode)")
        }
        for mode in 0..<2 {
            let fixture = Fixture(); let music = fixture.music()
            if mode == 0 { fixture.environment.sparing = true } else { fixture.environment.otherAudio = true }
            music.play(SongSource(received)!, automatic: true); await music.loaded()
            expect(fixture.requests.isEmpty && fixture.takes == 0, "data saver and existing audio block automatic received-note playback")
            music.play(SongSource(received)!); await music.loaded()
            expect(fixture.count("story_piece") == 1 && music.phase == .playing, "an explicit Play can stream while data saver is on")
            expect(fixture.requests[0].fields["id"] as? String == received.id && fixture.requests[0].fields["song"] as? Bool == false, "received audio uses only its exact listed story ID")
            music.stop()
        }
        let fixture = Fixture(), music = fixture.music()
        music.play(SongSource(selected)); await music.loaded()
        expect(fixture.count("story_piece") == 1 && fixture.output.opens == 1 && fixture.takes == 1, "preview takes one audio intent and opens after just one bounded piece")
        expect(fixture.requests[0].fields["song"] as? Bool == true && fixture.requests[0].fields["index"] as? Int == 0, "catalog previews route through Android's first piece")
        expect(fixture.output.source?.from == 12_500 && music.phase == .playing, "the output receives the chosen start")
        fixture.output.changed?(.position(20_000))
        expect(music.position == 20_000, "hardware position updates the selection progress")
        music.toggle(SongSource(selected))
        expect(music.phase == .paused && fixture.output.source == nil, "toggling a playing preview closes its output")
        music.toggle(SongSource(selected)); await music.loaded()
        expect(fixture.output.opens == 2, "an explicit resume can create a fresh bounded stream")
        fixture.output.changed?(.phase(.failed))
        expect(music.phase == .failed && fixture.output.source == nil, "output failure stops without whole-file fallback")
        expect(fixture.requests.allSatisfy { $0.operation == "story_piece" }, "preview never uses whole-song/file or raw URL operations")
        music.stop()
        let automaticFixture = Fixture(), automatic = automaticFixture.music()
        automatic.play(SongSource(received)!, automatic: true); await automatic.loaded(); automatic.stop()
        automatic.play(SongSource(received)!, automatic: true); await automatic.loaded()
        expect(automaticFixture.count("story_piece") == 1 && automatic.phase == .paused, "a returned foreground or ended interruption never auto-resumes the note")
        var expired = received; expired = NoteTarget(id: expired.id, person: expired.person, name: expired.name, text: expired.text, title: expired.title, artist: expired.artist, at: now.addingTimeInterval(-86_400), answer: true, from: 0)
        let expiredFixture = Fixture(), expiredMusic = expiredFixture.music()
        expiredMusic.play(SongSource(expired)!); await expiredMusic.loaded()
        expect(expiredFixture.requests.isEmpty, "expired musical notes never start playback")
    }

    private static func playbackRaces() async {
        for mode in 0..<8 {
            let fixture = Fixture(), music = fixture.music()
            fixture.intercept = { request in
                switch mode {
                case 0: fixture.environment.account = "333"
                case 1: fixture.environment.generation += 1
                case 2: fixture.environment.session = 9
                case 3: fixture.environment.enabled = false
                case 4: fixture.environment.foreground = false
                case 5: fixture.environment.callActive = true
                case 6: music.stop()
                default: fixture.output.invalidated?()
                }
                return fixture.answer(request)
            }
            music.play(SongSource(selected)); await music.loaded()
            expect(fixture.output.opens == 0 && music.phase == .paused, "a late first piece cannot play after a privacy boundary or cancellation: \(mode)")
        }
        let fixture = Fixture(), music = fixture.music()
        music.play(SongSource(selected)); await music.loaded()
        let oldCallback = fixture.output.changed!
        let oldPieces = fixture.output.pieces!
        music.stop()
        var next = selected; next.from = 30_000
        music.play(SongSource(next)); await music.loaded()
        oldCallback(.phase(.failed)); oldCallback(.position(88_000))
        expect(music.phase == .playing && music.position == next.from, "old audio callbacks cannot alter a newer preview")
        let requestCount = fixture.requests.count
        do { _ = try await oldPieces.read(at: SongPieces.size, count: 10); expect(false, "closed stream read") } catch {}
        expect(fixture.requests.count == requestCount, "closed streams cannot request a later piece")
        fixture.environment.callActive = true
        fixture.output.changed?(.position(31_000))
        expect(music.phase == .paused && fixture.output.source == nil, "a call taking audio stops the active preview")
        let failedFixture = Fixture(), failed = failedFixture.music()
        failedFixture.intercept = { _ in throw SongPieces.Failure.invalid }
        failed.play(SongSource(selected)); await failed.loaded()
        expect(failed.phase == .failed && failedFixture.output.opens == 0 && failedFixture.requests.count == 1, "failed audio reads never retry or switch to a full download")
    }

    private static func pieces() async throws {
        var indexes: [Int] = []
        let pieces = try await SongPieces(current: { true }, fetch: { index in indexes.append(index); return frame(index: index) })
        expect(indexes == [0] && pieces.total == 65_539, "opening reads only the first piece")
        let first = try await pieces.read(at: 32_760, count: 50)
        expect(first.count == 8 && indexes == [0], "a read ends at the piece boundary")
        let second = try await pieces.read(at: 32_768, count: 100_000)
        expect(second.count == 32_768 && indexes == [0, 1], "even a huge decoder read requests one piece")
        let last = try await pieces.read(at: 65_536, count: Int.max)
        expect(last.count == 3 && indexes == [0, 1, 2], "the final piece is exactly the remaining bytes")
        let eof = try await pieces.read(at: 65_539, count: 1)
        expect(eof.isEmpty && indexes.count == 3, "EOF needs no request")
        for (offset, count) in [(-1, 1), (65_540, 1), (0, -1)] {
            do { _ = try await pieces.read(at: offset, count: count); expect(false, "invalid range") } catch {}
        }
        pieces.close()
        do { _ = try await pieces.read(at: 0, count: 1); expect(false, "closed cached read") } catch {}
        for mode in 0..<8 {
            do {
                _ = try await SongPieces(current: { true }, fetch: { _ in
                    var row = frame(index: 0)
                    switch mode {
                    case 0: row["total"] = true
                    case 1: row["total"] = 0
                    case 2: row["total"] = SongPieces.maximum + 1
                    case 3: row["size"] = 131_072
                    case 4: row["bytes"] = Data(repeating: 0, count: SongPieces.size - 1).base64EncodedString()
                    case 5: row["bytes"] = Data(repeating: 0, count: SongPieces.size + 1).base64EncodedString()
                    case 6: row["bytes"] = "not base64"
                    default: row["total"] = 65_539.5
                    }
                    return row
                })
                expect(false, "malformed first audio piece: \(mode)")
            } catch { expect(true, "malformed piece refused") }
        }
    }

    private static func pieceRaces() async throws {
        var current = true, reads = 0
        let pieces = try await SongPieces(current: { current }, fetch: { index in
            reads += 1
            if index > 0 { current = false }
            return frame(index: index)
        })
        do { _ = try await pieces.read(at: SongPieces.size, count: 10); expect(false, "late invalidated piece") } catch {}
        expect(reads == 2, "the in-flight piece is discarded when the context changes")
        do { _ = try await pieces.read(at: 0, count: 1); expect(false, "invalidated cached read") } catch {}
        expect(reads == 2, "invalidated sources cannot request again or expose cached bytes")
        var changedReads = 0
        let changed = try await SongPieces(current: { true }, fetch: { index in
            changedReads += 1
            return frame(index: index, total: index == 0 ? 65_539 : 65_540)
        })
        do { _ = try await changed.read(at: SongPieces.size, count: 10); expect(false, "changed total") } catch {}
        expect(changedReads == 2, "a different recording length cannot be spliced into this stream")
        var cacheReads: [Int] = []
        let cache = try await SongPieces(current: { true }, fetch: { index in cacheReads.append(index); return frame(index: index, total: SongPieces.size * 10) })
        for index in 1...9 { _ = try await cache.read(at: index * SongPieces.size, count: 1) }
        _ = try await cache.read(at: 0, count: 1)
        expect(cacheReads == Array(0...9) + [0], "the bounded eight-piece cache evicts old audio")
        cache.close(); changed.close(); pieces.close()
    }
}
