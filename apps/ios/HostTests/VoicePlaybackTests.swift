import Foundation

@main struct VoicePlaybackTests {
    @MainActor private static var assertions = 0
    @MainActor private static var folder: URL!

    @MainActor private static func check(_ value: @autoclosure () -> Bool, _ message: String, line: UInt = #line) {
        assertions += 1
        guard value() else { fatalError("Line \(line): \(message)") }
    }

    @MainActor private static func audio(_ duration: Double = 60) -> URL {
        let url = folder.appendingPathComponent(UUID().uuidString + ".m4a")
        try! Data("synthetic AAC payload".utf8).write(to: url)
        AVAudioRecorder.lengths[url] = duration
        return url
    }

    @MainActor private static func turns() async { for _ in 0..<30 { await Task.yield() } }
    @MainActor private static func bubble(_ model: Model, _ id: String = "message") -> VoiceBubble {
        VoiceBubble(model: model, media: model.media, player: model.player, message: Message(id: id, thread: "thread"))
    }

    @MainActor private static func post(_ name: Notification.Name, _ fields: [AnyHashable: Any]? = nil) {
        NotificationCenter.default.post(name: name, object: nil, userInfo: fields)
    }

    @MainActor static func main() async {
        folder = URL(fileURLWithPath: CommandLine.arguments[1])
        timeline()
        await metadata()
        await playback()
        await failures()
        await notifications()
        await requests()
        await contexts()
        await lifetime()
        print("Voice playback: \(assertions) assertions passed (production player, timeline and bubble actions + synthetic AV).")
    }

    @MainActor private static func metadata() async {
        let model = Model(), row = bubble(model)
        row.visible = false
        model.calls.active = true
        await row.loadFacts()
        check(row.facts?.seconds == 9 && model.player.current == nil, "local duration loads before appearance without taking audio focus")
        let changed = bubble(model)
        model.media.beforeFacts = { model.accountGeneration += 1 }
        await changed.loadFacts()
        check(changed.facts == nil, "late metadata cannot cross an account switch")
        model.media.beforeFacts = { model.hidden = true }
        await changed.loadFacts()
        check(changed.facts == nil, "lock suppresses late metadata")
        model.media.beforeFacts = nil
        model.hidden = false
        await changed.loadFacts()
        check(changed.facts?.seconds == 9, "unlocked rows can reload their duration")
    }

    @MainActor private static func timeline() {
        check(VoiceTimeline.seek(-0.5, duration: 80) == 0, "negative seeks stop at start")
        check(VoiceTimeline.seek(1.5, duration: 80) == 80, "seeking reaches the actual end")
        check(VoiceTimeline.adjusted(0, duration: 80, forward: true) == 0.125, "VoiceOver increments ten seconds")
        check(VoiceTimeline.adjusted(0.5, duration: 80, forward: false) == 0.375, "VoiceOver decrements ten seconds")
        check(VoiceTimeline.adjusted(0.95, duration: 80, forward: true) == 1, "VoiceOver clamps at end")
        check(VoiceTimeline.adjusted(0.05, duration: 80, forward: false) == 0, "VoiceOver clamps at start")
        check(VoiceTimeline.adjusted(0, duration: 2, forward: true) == 1, "short recordings are adjustable")
        for invalid in [0.0, -1, .nan, .infinity, -.infinity] {
            check(VoiceTimeline.adjusted(0.5, duration: invalid, forward: true) == nil, "unavailable durations have no adjustment")
            check(VoiceTimeline.time(12, duration: invalid) == 0, "invalid durations cannot reach hardware")
        }
        for invalid in [Double.nan, .infinity, -.infinity] {
            check(VoiceTimeline.seek(invalid, duration: 80) == 0, "nonfinite seeking is bounded")
            check(VoiceTimeline.adjusted(invalid, duration: 80, forward: false) == nil, "invalid progress cannot be adjusted")
        }
        check(VoiceTimeline.value(0.25, duration: 80) == "20 seconds of 1 minute, 20 seconds", "accessible position includes elapsed time and total")
        check(VoiceTimeline.value(1, duration: 61) == "1 minute, 1 second of 1 minute, 1 second", "accessible time uses singular units")
        check(VoiceTimeline.value(0, duration: .nan) == "Duration unavailable", "no nonfinite spoken times")
    }

    @MainActor private static func playback() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let player = VoicePlayer(), first = audio(), second = audio(90)
        player.toggle("first", first)
        let old = AVAudioPlayer.instances.last!
        check(player.playing && player.current == "first" && player.at == 0 && player.length == 60, "start publishes real playable state")
        check(session.active && old.isPlaying && old.enableRate && old.rate == 1, "start owns playback audio")
        old.currentTime = 17.5
        player.toggle("first", first)
        check(!player.playing && !session.active && player.at == 17.5, "user pause snapshots actual hardware position")
        player.seek(0.5)
        check(player.at == 30 && old.currentTime == 30 && !old.isPlaying, "paused seeking never starts audio")
        player.toggle("first", first)
        check(player.playing && old.currentTime == 30 && AVAudioPlayer.instances.last === old, "user resume preserves seek and reactivates session")
        player.faster()
        check(player.speed == 1.5 && old.rate == 1.5, "speed applies to hardware")
        player.toggle("second", second)
        let fresh = AVAudioPlayer.instances.last!
        check(player.playing && player.current == "second" && fresh !== old && fresh.rate == 1.5, "switching clip preserves preferred speed only")
        check(old.stops == 1 && old.delegate == nil && player.at == 0 && player.length == 90, "old player detaches before new one starts")
        let deactivations = session.deactivations, notices = Toast.messages.count
        player.audioPlayerDidFinishPlaying(old, successfully: true)
        player.audioPlayerDecodeErrorDidOccur(old, error: nil)
        await turns()
        check(player.playing && player.current == "second" && fresh.isPlaying, "stale delegate events leave the newer clip playing")
        check(session.deactivations == deactivations && Toast.messages.count == notices, "stale delegates cannot deactivate audio or announce errors")
        fresh.complete()
        await turns()
        check(!player.playing && player.current == nil && player.at == 0 && player.length == 0 && !session.active, "completion clears UI and releases owned audio")
        let released = session.deactivations
        player.stop()
        check(session.deactivations == released, "idle stop never deactivates another session")
    }

    @MainActor private static func failures() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let player = VoicePlayer(), file = audio()
        player.toggle("clip", file)
        player.seek(0.4)
        player.toggle("clip", file)
        AVAudioPlayer.failsToPlay = true
        player.toggle("clip", file)
        check(!player.playing && player.current == "clip" && player.at == 24 && !session.active, "refused resume stays paused at saved position")
        AVAudioPlayer.failsToPlay = false
        player.toggle("clip", file)
        let resumed = AVAudioPlayer.instances.last!
        check(player.playing && resumed.currentTime == 24, "retry reconstructs player at saved position")
        resumed.currentTime = 29
        resumed.fail()
        await turns()
        check(!player.playing && player.at == 29 && player.length == 60 && !session.active, "decode failure preserves timeline and releases audio")
        player.toggle("clip", file)
        let fresh = AVAudioPlayer.instances.last!
        check(fresh !== resumed && fresh.currentTime == 29 && player.playing, "decode retry uses fresh hardware at preserved position")
        fresh.currentTime = 34
        fresh.complete(successfully: false)
        await turns()
        check(!player.playing && player.current == "clip" && player.at == 34 && !session.active, "unsuccessful completion is recoverable failure")
        player.toggle("clip", file)
        let silent = AVAudioPlayer.instances.last!
        silent.currentTime = 39
        silent.isPlaying = false
        try! await Task.sleep(nanoseconds: 100_000_000)
        check(!player.playing && player.at == 39 && !session.active, "polling reconciles a stopped player with no delegate callback")
        player.seek(.nan)
        check(player.at == 39, "nonfinite player seek is ignored")
        player.seek(-1)
        check(player.at == 0, "player seek clamps at zero")
        player.seek(2)
        player.toggle("clip", file)
        check(player.playing && player.at == 0, "play at the end explicitly replays from start")
        player.seek(0.75)
        let finishing = AVAudioPlayer.instances.last!
        finishing.currentTime = 0
        finishing.isPlaying = false
        let notices = Toast.messages.count
        try! await Task.sleep(nanoseconds: 100_000_000)
        check(!player.playing && player.at == 45, "clock can pause before natural completion callback arrives")
        player.audioPlayerDidFinishPlaying(finishing, successfully: true)
        await turns()
        check(player.current == nil && Toast.messages.count == notices, "delayed natural completion resets without a false failure")

        player.toggle("clip", file)
        let stopped = AVAudioPlayer.instances.last!
        stopped.currentTime = 17
        stopped.isPlaying = false
        try! await Task.sleep(nanoseconds: 100_000_000)
        player.seek(0.5)
        player.audioPlayerDidFinishPlaying(stopped, successfully: true)
        await turns()
        check(player.at == 30 && player.current == "clip", "intentional seek retires a queued completion")
        player.toggle("clip", file)
        check(player.playing && AVAudioPlayer.instances.last?.currentTime == 30, "play after a silent stop rebuilds at user seek")
        player.stop()

        for failure in 0..<4 {
            session.failCategory = failure == 0
            session.failActivation = failure == 1
            AVAudioPlayer.failsToInitialize = failure == 2
            AVAudioPlayer.failsToPlay = failure == 3
            player.toggle("bad", audio())
            check(!player.playing && !session.active, "start failure cleans up activation: \(failure)")
            (session.failCategory, session.failActivation) = (false, false)
            (AVAudioPlayer.failsToInitialize, AVAudioPlayer.failsToPlay) = (false, false)
            player.stop()
        }
        for invalid in [0.0, -1, .nan, .infinity] {
            let activations = session.activations
            player.toggle("invalid", audio(invalid))
            check(!player.playing && session.activations == activations, "invalid file duration cannot activate audio")
            player.stop()
        }
    }

    @MainActor private static func notifications() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let player = VoicePlayer(), file = audio(100)
        player.toggle("clip", file)
        let first = AVAudioPlayer.instances.last!
        let names = [AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification,
                     AVAudioSession.mediaServicesWereLostNotification, UIApplication.willResignActiveNotification]
        let queued = names.map { ($0, NotificationCenter.default.snapshot($0)) }
        player.toggle("clip", file)
        player.toggle("clip", file)
        for (name, callbacks) in queued {
            let event = Notification(name: name, userInfo: [AVAudioSessionInterruptionTypeKey: NSNumber(value: 1),
                                                          AVAudioSessionRouteChangeReasonKey: NSNumber(value: 2)])
            for callback in callbacks { callback(event) }
        }
        check(player.playing && first.isPlaying, "notifications queued for a retired play cannot pause its replacement")
        first.currentTime = 31
        session.active = false // The system deactivates audio when the interruption begins.
        let deactivations = session.deactivations
        post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: NSNumber(value: 1)])
        check(!player.playing && player.current == "clip" && player.at == 31 && session.deactivations == deactivations, "interruption pauses and relinquishes session")
        player.toggle("clip", file)
        check(!player.playing && !session.active, "play cannot resume through an active interruption")
        post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: NSNumber(value: 0)])
        check(!player.playing, "interruption end never starts audio automatically")
        player.toggle("clip", file)
        check(player.playing && first.currentTime == 31 && session.active, "explicit resume after interruption preserves position")
        first.currentTime = 43
        post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: 2)])
        check(!player.playing && player.at == 43 && !session.active, "headset removal pauses without jumping to speaker")
        player.toggle("clip", file)
        post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: 3)])
        check(player.playing, "own delayed playback-category event is harmless")

        first.currentTime = 47
        try! session.setCategory(.playAndRecord, mode: .voiceChat)
        let beforeCall = session.deactivations
        post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: 3)])
        check(!player.playing && player.at == 47 && session.active && session.deactivations == beforeCall, "category takeover preserves active call session")
        player.audioPlayerDidFinishPlaying(first, successfully: true)
        player.audioPlayerDecodeErrorDidOccur(first, error: nil)
        await turns()
        player.stop()
        check(session.active && session.deactivations == beforeCall, "stale events and later stop cannot disrupt a call")

        player.toggle("new", file)
        try! session.setCategory(.playAndRecord, mode: .voiceChat)
        let beforeNotification = session.deactivations
        player.stop() // The call category changed, but its notification has not arrived yet.
        check(session.active && session.deactivations == beforeNotification, "stop checks actual audio ownership before a queued route event")

        player.toggle("lost", file)
        player.seek(0.63)
        let lost = AVAudioPlayer.instances.last!
        lost.isPlaying = false
        lost.currentTime = 0
        post(AVAudioSession.mediaServicesWereLostNotification)
        check(!player.playing && player.current == "lost" && player.at == 63 && lost.delegate == nil, "lost services discard invalid hardware while retaining last timeline")
        let count = AVAudioPlayer.instances.count
        player.toggle("lost", file)
        check(!player.playing && AVAudioPlayer.instances.count == count, "lost services block restart")
        post(AVAudioSession.mediaServicesWereResetNotification)
        check(!player.playing && player.at == 63, "services reset does not auto resume")
        player.toggle("lost", file)
        check(player.playing && AVAudioPlayer.instances.last?.currentTime == 63, "reset rebuilds on explicit play at retained position")
        post(AVAudioSession.routeChangeNotification, [AVAudioSessionRouteChangeReasonKey: NSNumber(value: 7)])
        check(!player.playing && !session.active, "no suitable route pauses safely")
        player.toggle("lost", file)
        post(UIApplication.willResignActiveNotification)
        check(!player.playing && player.at == 63, "deactivation preserves position without background playback")
        player.stop()
    }

    @MainActor private static func requests() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let model = Model(), file = audio(), view = bubble(Model())
        view.toggle()
        view.toggle()
        check(view.playback.loading, "intent reserves its loading state synchronously")
        await turns()
        check(view.media.requests == ["message"], "double tap starts one download")
        view.media.answer("message", file)
        await turns()
        check(view.player.playing && !view.playback.loading, "one download completion starts once, without toggling itself back to pause")
        view.player.stop()

        let first = bubble(model, "first"), second = bubble(model, "second")
        first.toggle()
        await turns()
        second.toggle()
        await turns()
        model.media.answer("second", file)
        await turns()
        model.media.answer("first", file)
        await turns()
        check(model.player.current == "second" && model.player.playing, "earlier download cannot replace a later selected clip")
        check(!first.playback.loading && !second.playback.loading, "superseded downloads clear only their own spinner")
        model.player.stop()

        first.toggle()
        await turns()
        second.toggle()
        await turns()
        first.cancelRequest()
        model.media.answer("first", file)
        await turns()
        check(second.playback.loading && model.player.current == nil, "old cancellation cannot clear newer global intent")
        model.media.answer("second", file)
        await turns()
        check(model.player.current == "second" && model.player.playing, "newer request survives older view disappearing")
        model.player.stop()

        first.toggle()
        await turns()
        first.cancelRequest()
        first.toggle()
        await turns()
        model.media.answer("first", file)
        await turns()
        check(first.playback.loading && model.player.current == nil, "late completion after reappearing cannot clear new loading state")
        model.media.answer("first", file)
        await turns()
        check(!first.playback.loading && model.player.current == "first" && model.player.playing, "reappeared view needs its own fresh completion")
        model.player.stop()

        first.toggle()
        first.cancelRequest() // Cancel before its Task has had a turn.
        let requestCount = model.media.requests.count
        await turns()
        check(model.media.requests.count == requestCount && !first.playback.loading, "cancelled intent never starts an unneeded fetch")
        first.toggle()
        await turns()
        let notices = Toast.messages.count
        model.media.answer("first", nil)
        await turns()
        check(!first.playback.loading && !model.player.playing && Toast.messages.count == notices + 1, "current failed download has retry feedback and no false playback")
        check(model.media.pendingCount == 0, "all synthetic downloads were consumed")

        for ending in 0..<3 {
            let next = Model(), loading = bubble(next, "next"), oldFile = audio()
            next.player.toggle("old", oldFile)
            let hardware = AVAudioPlayer.instances.last!
            loading.toggle()
            await turns()
            if ending == 0 { hardware.complete() }
            else if ending == 1 { hardware.fail() }
            else { hardware.isPlaying = false }
            try! await Task.sleep(nanoseconds: 100_000_000)
            check(!next.player.playing && loading.playback.loading, "old clip can end while another requested clip downloads: \(ending)")
            next.media.answer("next", file)
            await turns()
            check(next.player.current == "next" && next.player.playing, "old clip completion/failure cannot cancel newer downloading intent: \(ending)")
            next.player.stop()
        }
    }

    @MainActor private static func contexts() async {
        let file = audio()
        let changes: [(String, (Model, VoiceBubble) -> Void)] = [
            ("account switch", { model, _ in model.account = "second" }),
            ("same-account round trip", { model, _ in model.accountGeneration += 1 }),
            ("account busy", { model, _ in model.accountBusy = true }),
            ("sign out", { model, _ in model.account = nil }),
            ("session replacement", { model, _ in model.session = 2 }),
            ("inbox replacement", { model, _ in model.inbox = "other" }),
            ("retired media", { model, _ in model.media = Media() }),
            ("retired player", { model, _ in model.player = VoicePlayer() }),
            ("lock", { model, _ in model.hidden = true }),
            ("call", { model, _ in model.calls.active = true }),
            ("navigation", { model, _ in model.path = [.media("thread")] }),
            ("open menu", { model, _ in model.path = [.menu] }),
            ("view disappeared", { _, view in view.visible = false }),
            ("view reused", { _, view in view.appearance = UUID() }),
            ("background", { _, _ in UIApplication.shared.applicationState = .background }),
            ("protected data", { _, _ in UIApplication.shared.isProtectedDataAvailable = false }),
        ]
        for (name, change) in changes {
            let session = AVAudioSession.sharedInstance()
            session.reset()
            let model = Model(), view = bubble(model)
            view.toggle()
            await turns()
            check(view.media.pendingCount == 1, "download is pending before \(name)")
            change(model, view)
            let notices = Toast.messages.count
            view.media.answer("message", file)
            await turns()
            check(!view.player.playing && !view.playback.loading && !session.active, "late download cannot play after \(name)")
            check(Toast.messages.count == notices, "retired \(name) request stays silent")
            UIApplication.shared.applicationState = .active
            UIApplication.shared.isProtectedDataAvailable = true
        }

        let model = Model(), view = bubble(model)
        model.media.cached["message"] = file
        model.calls.active = true
        view.toggle()
        check(!model.player.playing && model.media.requests.isEmpty, "cached play also respects active call")
        model.calls.active = false
        view.visible = false
        view.toggle()
        check(!model.player.playing, "retired cached button cannot start playback")
        view.visible = true
        view.toggle()
        check(model.player.playing, "visible unlocked cached play is synchronous")
        model.player.stop()

        for event in [AVAudioSession.interruptionNotification, AVAudioSession.mediaServicesWereLostNotification,
                      UIApplication.willResignActiveNotification, UIApplication.protectedDataWillBecomeUnavailableNotification] {
            let next = Model(), pending = bubble(next)
            pending.toggle()
            await turns()
            post(event, [AVAudioSessionInterruptionTypeKey: NSNumber(value: 1)])
            if event == AVAudioSession.interruptionNotification {
                post(event, [AVAudioSessionInterruptionTypeKey: NSNumber(value: 0)])
            }
            if event == AVAudioSession.mediaServicesWereLostNotification { post(AVAudioSession.mediaServicesWereResetNotification) }
            pending.media.answer("message", file)
            await turns()
            check(!next.player.playing && !pending.playback.loading, "transient system event still retires an in-flight intent: \(event.rawValue)")
        }

        let transient = Model(), pending = bubble(transient)
        pending.toggle()
        await turns()
        transient.hidden = true
        pending.cancelRequest() // VoiceBubble's lock/call/navigation hooks use this same action.
        transient.hidden = false
        pending.media.answer("message", file)
        await turns()
        check(!transient.player.playing, "unlock cannot revive pre-lock intent")
    }

    @MainActor private static func lifetime() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        var player: VoicePlayer? = VoicePlayer()
        weak var weakPlayer = player
        player!.toggle("clip", audio())
        let hardware = AVAudioPlayer.instances.last!
        try! await Task.sleep(nanoseconds: 75_000_000)
        player = nil
        await turns()
        check(weakPlayer == nil && !hardware.isPlaying && !session.active, "timer and observers do not retain player or owned session")

        var retired: VoicePlayer? = VoicePlayer()
        retired!.toggle("clip", audio())
        try! session.setCategory(.playAndRecord, mode: .voiceChat)
        let before = session.deactivations
        retired = nil
        await turns()
        check(session.active && session.deactivations == before, "deinit cannot deactivate a call before takeover notification")
    }
}
