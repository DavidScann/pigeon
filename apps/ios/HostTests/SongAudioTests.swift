import Foundation

@main @MainActor struct SongAudioTests {
    private static var checks = 0
    private static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: UInt = #line) {
        checks += 1
        if !value() { fatalError("Song audio line \(line): \(message)") }
    }
    private static func turns() async { for _ in 0..<40 { await Task.yield() } }
    private static func post(_ name: Notification.Name, _ fields: [AnyHashable: Any]? = nil, object: Any? = nil) {
        NotificationCenter.default.post(name: name, object: object, userInfo: fields)
    }
    private static var source: SongSource {
        SongSource(SongSelection(track: SongTrack(id: "77", duration: 90_000, section: "", title: "Synthetic song", artist: ""), from: 12_500))
    }
    private static func frame(_ index: Int) -> [String: Any] {
        let length = min(32_768, 65_539 - index * 32_768)
        return ["total": 65_539, "size": 32_768, "bytes": Data(repeating: UInt8(index), count: length).base64EncodedString()]
    }

    @MainActor private final class Fixture {
        let audio = SongAudio()
        var live = true
        var phase: SongPlaybackPhase?
        var position = -1
        var reads: [Int] = []
        var fetch: ((Int) async throws -> [String: Any])?
        var player: AVPlayer!
        var item: AVPlayerItem!

        func open(duration: Double = 90, ready: Bool = true) async throws {
            UIApplication.shared.applicationState = .active
            UIApplication.shared.isProtectedDataAvailable = true
            let pieces = try await SongPieces(current: { [weak self] in self?.live == true }, fetch: { [weak self] index in
                guard let self else { throw CancellationError() }
                self.reads.append(index)
                if let fetch = self.fetch { return try await fetch(index) }
                return SongAudioTests.frame(index)
            })
            audio.open(pieces, source: SongAudioTests.source, current: { [weak self] in self?.live == true }) { [weak self] event in
                switch event { case .phase(let phase): self?.phase = phase; case .position(let position): self?.position = position }
            }
            player = AVPlayer.instances.last!; item = player.currentItem!
            item.duration = CMTime(seconds: duration, preferredTimescale: 1_000)
            if ready { item.status = .readyToPlay }
            await SongAudioTests.turns()
        }
    }

    static func main() async throws {
        try await looping()
        try await lifecycle()
        try await lateCallbacks()
        try await resources()
        try await resourceCancellation()
        await pendingIntent()
        print("SongAudioTests: \(checks) checks passed (production audio/stream bodies + synthetic AV; no audio/network).")
    }

    private static func looping() async throws {
        let fixture = Fixture(), session = AVAudioSession.sharedInstance()
        session.reset()
        try await fixture.open(ready: false)
        expect(fixture.player.plays == 0, "preview does not play before the item is ready")
        expect(fixture.reads == [0] && fixture.item.asset.url.scheme == "pigeon-note", "AVFoundation receives a local resource after one piece")
        expect(session.active && session.category == .playback && session.mode == .default, "music uses the ordinary media session")
        fixture.item.status = .readyToPlay
        await turns()
        expect(fixture.player.seeks == [12.5] && fixture.player.plays == 1, "preview starts at the selected millisecond offset")
        expect(fixture.item.forwardPlaybackEndTime.seconds == 42.5 && fixture.item.preferredForwardBufferDuration == 5, "the decoder has a hardware 30-second end and a short forward buffer")
        expect(fixture.phase == .playing, "ready playback publishes the actual player status")
        fixture.player.tick(18.75)
        expect(fixture.position == 18_750, "preview position comes from the hardware timeline")
        post(.AVPlayerItemDidPlayToEndTime, object: fixture.item)
        await turns()
        expect(fixture.player.seeks == [12.5, 12.5] && fixture.player.plays == 2, "completion loops only the chosen part")
        fixture.player.holdSeek = true
        post(.AVPlayerItemDidPlayToEndTime, object: fixture.item)
        post(.AVPlayerItemDidPlayToEndTime, object: fixture.item)
        expect(fixture.player.pendingSeeks.count == 1 && fixture.player.currentItem === fixture.item, "duplicate end notifications do not close an in-flight loop")
        let settled = fixture.player.pendingSeeks.removeFirst(); fixture.player.holdSeek = false; settled(true)
        await turns()
        fixture.audio.close()
        expect(!session.active && fixture.player.currentItem == nil, "closing detaches the asset and relinquishes owned audio")
        for duration in [20.0, 8.0] {
            let short = Fixture()
            try await short.open(duration: duration)
            expect(short.item.forwardPlaybackEndTime.seconds == duration, "short actual recordings stop at their real end")
            expect(short.player.seeks == [duration > 12.5 ? 12.5 : 0], "a stale start falls back to zero as on Android")
            short.audio.close()
        }
        let invalid = Fixture()
        try await invalid.open(duration: .nan)
        expect(invalid.phase == .failed && invalid.player.plays == 0, "invalid duration fails before playback")
        invalid.audio.close()
    }

    private static func lifecycle() async throws {
        let session = AVAudioSession.sharedInstance()
        for mode in 0..<7 {
            let fixture = Fixture()
            session.reset(); try await fixture.open()
            let played = fixture.player.plays, deactivated = session.deactivations
            switch mode {
            case 0: post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: NSNumber(value: AVAudioSession.InterruptionType.began.rawValue)])
            case 1: post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue)])
            case 2: UIApplication.shared.applicationState = .background; post(UIApplication.willResignActiveNotification)
            case 3: UIApplication.shared.isProtectedDataAvailable = false; post(UIApplication.protectedDataWillBecomeUnavailableNotification)
            case 4: post(AVAudioSession.mediaServicesWereLostNotification)
            case 5:
                try session.setCategory(.playAndRecord, mode: .voiceChat)
                post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: AVAudioSession.RouteChangeReason.categoryChange.rawValue)])
            default:
                try session.setCategory(.playback, mode: .spokenAudio)
                post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: AVAudioSession.RouteChangeReason.categoryChange.rawValue)])
            }
            expect(fixture.phase == .paused && fixture.player.currentItem == nil, "audio loss closes the preview: \(mode)")
            if mode >= 5 { expect(session.deactivations == deactivated && session.active, "music never deactivates a call or another player taking the session") }
            UIApplication.shared.applicationState = .active; UIApplication.shared.isProtectedDataAvailable = true
            post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: NSNumber(value: AVAudioSession.InterruptionType.ended.rawValue)])
            post(AVAudioSession.mediaServicesWereResetNotification)
            await turns()
            expect(fixture.player.plays == played, "a restored route/foreground/audio service does not automatically resume: \(mode)")
            fixture.audio.close()
        }
        let refused = Fixture()
        session.reset(); session.failActivation = true
        let pieces = try await SongPieces(current: { true }, fetch: { frame($0) })
        var failed = false
        let before = AVPlayer.instances.count
        refused.audio.open(pieces, source: source, current: { true }) { if case .phase(.failed) = $0 { failed = true } }
        expect(failed && AVPlayer.instances.count == before, "failed activation cannot create a bypass player")
        session.failActivation = false; refused.audio.close(); pieces.close()
    }

    private static func lateCallbacks() async throws {
        let fixture = Fixture()
        try await fixture.open()
        let old = fixture.player!, oldItem = fixture.item!
        let oldEnd = NotificationCenter.default.snapshot(.AVPlayerItemDidPlayToEndTime)
        old.holdSeek = true
        post(.AVPlayerItemDidPlayToEndTime, object: oldItem)
        let completion = old.pendingSeeks.removeFirst()
        fixture.audio.close()
        try await fixture.open()
        let fresh = fixture.player!, seeks = fresh.seeks
        completion(true)
        for callback in oldEnd { callback(Notification(name: .AVPlayerItemDidPlayToEndTime, object: oldItem)) }
        oldItem.status = .failed; old.tick(88)
        await turns()
        expect(fixture.player === fresh && fixture.phase == .playing && fresh.seeks == seeks, "late end, seek and KVO callbacks leave a newer preview alone")
        post(.AVPlayerItemFailedToPlayToEndTime, object: fixture.item)
        expect(fixture.phase == .failed && fresh.currentItem == nil, "decoder end failures close the resource without fallback")
        fixture.audio.close()
    }

    private static func resources() async throws {
        let fixture = Fixture()
        try await fixture.open()
        let loader = fixture.item.asset.resourceLoader
        let information = AVAssetResourceLoadingRequest()
        expect(loader.load(information), "content information is served locally")
        expect(information.contentInformationRequest?.contentLength == 65_539 && information.contentInformationRequest?.contentType == UTType.mpeg4Audio.identifier, "the loader supplies the bounded audio type and exact length")
        expect(information.finishes == 1 && fixture.reads == [0], "metadata never requests the rest of the recording")
        let request = AVAssetResourceLoadingRequest(offset: 32_760, count: 30)
        expect(loader.load(request), "the decoder can ask across a piece boundary")
        await turns()
        expect(request.dataRequest?.responses.map(\.count) == [8, 22] && request.finishes == 1 && request.error == nil, "each piece is delivered once and the requested range finishes once")
        expect(fixture.reads == [0, 1], "a short decoder range does not cause a whole-song download")
        let invalid = AVAssetResourceLoadingRequest(offset: -1, count: 1)
        expect(loader.load(invalid), "malformed ranges finish through the error path")
        await turns()
        expect(invalid.finishes == 1 && invalid.error != nil && fixture.phase == .failed, "an invalid resource read reports one failure and closes output")
        fixture.audio.close()
    }

    private static func resourceCancellation() async throws {
        for privacy in [false, true] {
            let fixture = Fixture()
            var waiting: CheckedContinuation<[String: Any], Never>?
            fixture.fetch = { index in
                if index == 0 { return frame(index) }
                return await withCheckedContinuation { waiting = $0 }
            }
            try await fixture.open()
            let loader = fixture.item.asset.resourceLoader
            let request = AVAssetResourceLoadingRequest(offset: 32_768, count: 10)
            expect(loader.load(request), "start a delayed resource request")
            await turns()
            expect(waiting != nil && fixture.reads == [0, 1], "the synthetic second piece is in flight")
            if privacy { fixture.live = false; fixture.audio.close() } else { loader.cancel(request) }
            waiting!.resume(returning: frame(1)); waiting = nil
            await turns()
            expect(request.dataRequest?.responses.isEmpty == true, "canceled or private bytes never reach the decoder")
            expect(request.finishes == (privacy ? 1 : 0), "close finishes an outstanding request only once; a canceled AV request needs no finish")
            fixture.audio.close()
        }
    }

    private static func pendingIntent() async {
        for mode in 0..<4 {
            UIApplication.shared.applicationState = .active
            UIApplication.shared.isProtectedDataAvailable = true
            let output = SongAudio()
            let actual = NoteSong(output: output)
            let environment = NoteEnvironment(enabled: true, online: true, account: "111", session: 7, sendingAllowed: true, sparing: false)
            var waiting: CheckedContinuation<[String: Any], Never>?
            actual.configure(environment: { environment }, ask: { _, _, _ in
                await withCheckedContinuation { waiting = $0 }
            }, takeAudio: {})
            let before = AVPlayer.instances.count
            actual.play(source)
            await turns()
            expect(waiting != nil, "the first music piece is pending before a lifecycle event")
            switch mode {
            case 0:
                post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: NSNumber(value: AVAudioSession.InterruptionType.began.rawValue)])
                post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: NSNumber(value: AVAudioSession.InterruptionType.ended.rawValue)])
            case 1: post(UIApplication.willResignActiveNotification)
            case 2: post(UIApplication.protectedDataWillBecomeUnavailableNotification)
            default: post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue)])
            }
            waiting!.resume(returning: frame(0)); waiting = nil
            await turns()
            expect(actual.phase == .paused && AVPlayer.instances.count == before, "a lifecycle event cancels pending playback even if the app/audio route has already recovered: \(mode)")
            actual.stop()
        }
    }
}
