import Foundation

@main struct CallMediaTests {
    @MainActor private static var assertions = 0
    @MainActor private static var folder: URL!

    @MainActor private static func check(_ value: @autoclosure () -> Bool, _ message: String, line: UInt = #line) {
        assertions += 1
        guard value() else { fatalError("Line \(line): \(message)") }
    }

    @MainActor private static func turns() async { for _ in 0..<30 { await Task.yield() } }

    @MainActor private static func clip(_ seconds: Double = 5) -> URL {
        let file = folder.appendingPathComponent(UUID().uuidString + ".m4a")
        try! Data("synthetic AAC".utf8).write(to: file)
        AVAudioRecorder.lengths[file] = seconds
        return file
    }

    @MainActor private static func callAudio() {
        try! AVAudioSession.sharedInstance().setCategory(.playAndRecord, mode: .voiceChat)
        try! AVAudioSession.sharedInstance().setActive(true)
    }

    @MainActor private static func intact(_ activations: Int, _ deactivations: Int, _ message: String) {
        let session = AVAudioSession.sharedInstance()
        check(session.active && session.category == .playAndRecord && session.mode == .voiceChat
                && session.activations == activations && session.deactivations == deactivations, message)
    }

    @MainActor static func main() async {
        folder = URL(fileURLWithPath: CommandLine.arguments[1])
        await observation()
        await nativePlayback()
        await gallery()
        await stories()
        await storyContext()
        await onceVideos()
        await voicePlayback()
        await recording()
        print("Call media: \(assertions) assertions passed (production observer, gallery/story/once tasks, voice and playback guard; synthetic AV).")
    }

    @MainActor private static func observation() async {
        CallMedia.shared.update(blocked: false)
        let calls = Calls(), observer = CallMediaObserver()
        observer.attach(calls)
        let ticket = CallMedia.shared.generation
        check(CallMedia.shared.permits(ticket), "idle audio can start")
        var stops = 0, stoppedBeforeCurrentChanged = false
        let token = NotificationCenter.default.addObserver(forName: CallMedia.blockedNotification, object: nil, queue: nil) { _ in
            MainActor.assumeIsolated { stops += 1; stoppedBeforeCurrentChanged = calls.current == nil }
        }
        let first = CallSession(.preparing)
        calls.current = first
        check(CallMedia.shared.blocked && stops == 1 && stoppedBeforeCurrentChanged, "call reserves audio synchronously before current willSet completes")
        check(!CallMedia.shared.permits(ticket), "call start invalidates outstanding media")
        let blockedGeneration = CallMedia.shared.generation
        for phase in [CallPhase.ringing, .connecting, .talking, .reconnecting] { first.phase = phase }
        calls.presented = nil
        calls.waiting = CallSession(.incoming)
        observer.attach(calls)
        check(CallMedia.shared.blocked && stops == 1 && CallMedia.shared.generation == blockedGeneration,
              "minimize, reconnect, waiting offers and repeated root appearance cannot release or repeat the stop")
        first.phase = .ended("done")
        check(!CallMedia.shared.blocked && !CallMedia.shared.permits(ticket), "nested ended payload releases without reviving pre-call media")
        let second = CallSession(.incoming)
        calls.current = second
        first.phase = .ended("late stale event")
        check(CallMedia.shared.blocked && stops == 2, "old call phase cannot release incoming call audio")
        calls.current = nil
        second.phase = .talking
        check(!CallMedia.shared.blocked, "removed call cannot reserve audio again")
        NotificationCenter.default.removeObserver(token)
    }

    @MainActor private static func nativePlayback() async {
        let calls = Calls(), observer = CallMediaObserver(), protection = CallMediaPlayback()
        observer.attach(calls)
        let ticket = CallMedia.shared.generation
        let player = AVPlayer(url: folder.appendingPathComponent("movie.mp4"))
        check(protection.prepare(player, ticket: ticket), "idle video can configure playback")
        protection.play()
        check(player.playing && AVAudioSession.sharedInstance().mode == .moviePlayback, "ordinary video plays")
        let call = CallSession(.preparing)
        calls.current = call
        check(!player.playing && player.isMuted && player.currentItem == nil, "call synchronously mutes, pauses and detaches retained video")
        callAudio()
        let session = AVAudioSession.sharedInstance(), activations = session.activations, deactivations = session.deactivations
        let late = AVPlayer(url: folder.appendingPathComponent("late.mp4"))
        check(!protection.prepare(late, ticket: ticket) && late.currentItem == nil, "late video cannot attach under call")
        protection.play(); player.play(); late.play(); protection.stop()
        intact(activations, deactivations, "native replay and late teardown cannot activate or change call audio")
        call.phase = .ended("done")
        check(!protection.prepare(AVPlayer(url: folder.appendingPathComponent("stale.mp4")), ticket: ticket),
              "late completion spanning a whole call cannot start after it")
        let next = AVPlayer(url: folder.appendingPathComponent("fresh.mp4"))
        check(protection.prepare(next, ticket: CallMedia.shared.generation), "fresh user playback is available after the call")
        protection.play(); check(next.playing, "fresh video plays after call")
        protection.stop()
    }

    @MainActor private static func gallery() async {
        let calls = Calls(), observer = CallMediaObserver(), model = Model()
        observer.attach(calls)
        let media = model.media
        let shown = CallMediaShown(model: model, media: media, message: Message(kind: .video))
        await shown.load()
        let retained = shown.player!
        check(retained.playing, "gallery local video uses protected playback")
        let call = CallSession(.preparing)
        calls.current = call; callAudio()
        let session = AVAudioSession.sharedInstance(), activations = session.activations, deactivations = session.deactivations
        check(retained.currentItem == nil && retained.isMuted, "call detaches a gallery video")
        retained.play()
        await shown.load()
        check(shown.player == nil && !shown.failed && shown.image != nil, "gallery keeps its poster during a call")
        let photo = CallMediaShown(model: model, media: media, message: Message(kind: .image))
        media.local = folder.appendingPathComponent("photo.jpg")
        await photo.load()
        check(photo.image != nil && photo.detailFile?.generation == model.accountGeneration && !photo.failed,
              "ordinary photos and zoom source load during a call")
        let gif = CallMediaShown(model: model, media: media, message: Message(kind: .gif))
        media.local = folder.appendingPathComponent("moving.gif")
        await gif.load()
        check(gif.image != nil && gif.player == nil && !gif.failed, "decoded GIF photos do not require audio")
        media.local = folder.appendingPathComponent("moving.mp4")
        await gif.load()
        check(gif.player == nil, "video-backed GIF cannot take call audio")
        shown.stop(); photo.stop(); gif.stop()
        intact(activations, deactivations, "gallery media and teardown preserve call audio")
        call.phase = .ended("done")
        media.local = folder.appendingPathComponent("movie.mp4")
        let late = CallMediaShown(model: model, media: media, message: Message(kind: .video))
        media.beforeFile = {
            calls.current = CallSession(.preparing)
            calls.current?.phase = .ended("quick call")
        }
        await late.load()
        check(late.player == nil, "local video download spanning a start+end is stale")
        media.beforeFile = nil
        let stream = VideoStream()
        media.nextStream = stream
        media.beforeStream = { calls.current = CallSession(.incoming) }
        await late.load()
        check(late.player == nil && stream.closed, "stream opened during call start is closed without attachment")
        media.nextStream = nil; media.beforeStream = nil; calls.current = nil
    }

    @MainActor private static func stories() async {
        let calls = Calls(), observer = CallMediaObserver(), model = Model(), story = StoryPlayback()
        observer.attach(calls)
        await story.load(StoryCard(kind: .video), model: model)
        story.pause(false)
        let retained = story.player!
        check(retained.playing, "ordinary video story starts through protected playback")
        let call = CallSession(.incoming)
        calls.current = call; callAudio()
        let session = AVAudioSession.sharedInstance(), activations = session.activations, deactivations = session.deactivations
        story.pause(false); retained.play()
        check(!retained.playing && retained.currentItem == nil, "story resume and retained native player cannot play over incoming call")
        await story.load(StoryCard(kind: .video), model: model)
        check(story.player == nil && story.image != nil && !story.failed, "video story retains its poster during call")
        await story.load(StoryCard(kind: .image), model: model)
        check(story.image != nil && story.ready, "photo story stays available")
        story.pause(false); story.close()
        intact(activations, deactivations, "story photo, pause and close never mutate call audio")
        call.phase = .ended("done")
        story.files.beforeMedia = { _ in
            calls.current = CallSession(.preparing)
            calls.current?.phase = .ended("quick call")
        }
        await story.load(StoryCard(kind: .video), model: model)
        check(story.player == nil, "story file returning after a whole call cannot start")
        story.files.beforeMedia = nil
        await story.load(StoryCard(kind: .video), model: model)
        story.pause(false)
        check(story.player?.playing == true, "story can be loaded again after call end")
        story.close()
    }

    @MainActor private static func onceVideos() async {
        let calls = Calls(), observer = CallMediaObserver(), model = Model()
        observer.attach(calls)
        let call = CallSession(.talking)
        calls.current = call; callAudio()
        let session = AVAudioSession.sharedInstance(), activations = session.activations, deactivations = session.deactivations
        let blocked = CallMediaOnce(model: model, message: Message(kind: .onceVideo))
        await blocked.load()
        check(blocked.callBlocked && model.requests.isEmpty && blocked.player == nil && blocked.loader == nil,
              "opening a once-video during a call fetches no private bytes and sends no opened receipt")
        let photo = CallMediaOnce(model: model, message: Message(kind: .oncePhoto))
        await photo.load()
        check(photo.image != nil && model.requests == ["view_once", "open_view_once"],
              "once-photo still follows its original fetch, open receipt, display sequence")
        photo.clear()
        intact(activations, deactivations, "once-photo and protected video do not change the call session")
        call.phase = .ended("done")
        let beforeFetch = Model(), late = CallMediaOnce(model: beforeFetch, message: Message(kind: .onceVideo))
        beforeFetch.beforeAsk = { name in if name == "view_once" {
            calls.current = CallSession(.preparing)
            calls.current?.phase = .ended("quick call")
        } }
        await late.load()
        check(late.dismissed && late.player == nil && late.loader == nil && beforeFetch.requests == ["view_once"],
              "call during byte fetch closes once-video without sending the open receipt")
        let opening = Model(), once = CallMediaOnce(model: opening, message: Message(kind: .onceVideo))
        opening.beforeAsk = { name in if name == "open_view_once" { calls.current = CallSession(.incoming); callAudio() } }
        await once.load()
        check(once.dismissed && once.player == nil && once.loader == nil && once.image == nil,
              "call arriving during opened request never reveals or attaches the once-video")
        calls.current = nil
        let idle = Model(), playable = CallMediaOnce(model: idle, message: Message(kind: .onceVideo))
        await playable.load()
        playable.playback.play()
        let retained = playable.player!
        check(retained.playing && !retained.allowsExternalPlayback && playable.loader != nil
                && idle.requests == ["view_once", "open_view_once"], "ordinary once-video stays in memory and forbids external playback")
        calls.current = CallSession(.preparing); callAudio()
        let active = session.activations, inactive = session.deactivations
        playable.clear(); retained.play()
        check(playable.closed && playable.player == nil && playable.loader == nil && playable.image == nil
                && retained.currentItem == nil, "once-video close clears private media and retained player item")
        intact(active, inactive, "once-video close and retained controls preserve call audio")
        calls.current = nil
    }

    @MainActor private static func storyContext() async {
        let calls = Calls(), observer = CallMediaObserver(), model = Model()
        observer.attach(calls)
        let view = CallMediaStoryView(model: model, cursor: StoryCursor(shown: StoryCard(kind: .video)))
        await view.load()
        check(view.loadedStory == "story" && view.thread == "story-thread" && !view.noticed, "first story load retains the ordinary context setup")
        view.noticed = true; view.reply = "unsent story reply"; view.writing = true; view.held = true
        let call = CallSession(.preparing)
        calls.current = call
        await view.load(preserveContext: true)
        check(view.noticed && view.reply == "unsent story reply" && view.writing && view.held,
              "call interrupt preserves the story receipt decision, draft and input state")
        check(view.playback.player == nil, "story context preservation never bypasses the call audio block")
        call.phase = .ended("done")
        await view.load(preserveContext: true)
        check(view.noticed && view.reply == "unsent story reply" && view.thread == "story-thread",
              "post-call video reload also preserves read receipt and reply state")
        await view.load()
        check(!view.noticed && view.reply.isEmpty && !view.writing && !view.held,
              "normal explicit story load keeps its original reset behavior")
        view.playback.close()
    }

    @MainActor private static func voicePlayback() async {
        let calls = Calls(), observer = CallMediaObserver(), player = VoicePlayer(), file = clip()
        observer.attach(calls)
        player.toggle("voice", file)
        let retained = AVAudioPlayer.instances.last!
        retained.currentTime = 2
        let request = player.requestPlayback()!
        let call = CallSession(.preparing)
        calls.current = call
        check(!player.playing && !retained.isPlaying && !player.wants(request), "call synchronously pauses voice and invalidates pending downloads")
        callAudio()
        let session = AVAudioSession.sharedInstance(), active = session.activations, inactive = session.deactivations
        check(player.requestPlayback() == nil, "voice download request refuses call audio")
        player.toggle("other", file); player.seek(0.5); player.faster(); player.stop()
        intact(active, inactive, "voice actions and cleanup cannot steal or deactivate call audio")
        call.phase = .ended("done")
        check(!player.wants(request) && !player.playing, "voice does not auto-resume or revive its old download after call")
        player.toggle("fresh", file)
        check(player.playing, "new voice intent can play after call")
        player.stop()
    }

    @MainActor private static func recording() async {
        let calls = Calls(), observer = CallMediaObserver(), recorder = Recorder()
        observer.attach(calls)
        let file = folder.appendingPathComponent("recording.m4a")
        recorder.start(at: file, mode: .held)
        let hardware = AVAudioRecorder.instances.last!
        hardware.currentTime = 4
        let call = CallSession(.preparing)
        calls.current = call
        check(!hardware.isRecording && recorder.reviewing && recorder.seconds == 4 && FileManager.default.fileExists(atPath: file.path),
              "call stops microphone into review and keeps the unsent clip")
        check(recorder.released(cancelled: false) == nil, "held release after call interruption cannot send")
        callAudio()
        let session = AVAudioSession.sharedInstance(), active = session.activations, inactive = session.deactivations
        let count = AVAudioRecorder.instances.count
        let blocked = Recorder()
        recorder.togglePlayback(); blocked.start(at: folder.appendingPathComponent("blocked.m4a"))
        check(!recorder.playing && !blocked.showing && AVAudioRecorder.instances.count == count, "new record and review playback refuse active call")
        recorder.seek(0.5)
        intact(active, inactive, "recorder actions leave call audio intact")
        call.phase = .ended("done")
        check(recorder.reviewing && !recorder.playing, "ending call never automatically records or plays")
        recorder.togglePlayback()
        let preview = AVAudioPlayer.instances.last!
        check(preview.isPlaying, "explicit review works after call")
        calls.current = CallSession(.incoming)
        check(!preview.isPlaying && !recorder.playing && recorder.reviewing, "incoming call also stops unsent review playback")
        callAudio(); recorder.discard(); calls.current = nil

        let pending = Recorder()
        session.recordPermission = .undetermined
        pending.start(at: folder.appendingPathComponent("permission.m4a"))
        await turns()
        check(pending.pending && !session.requests.isEmpty, "permission is pending before call")
        calls.current = CallSession(.preparing)
        calls.current?.phase = .ended("quick call")
        let before = AVAudioRecorder.instances.count
        session.answer(true)
        await turns()
        NotificationCenter.default.post(name: UIApplication.didBecomeActiveNotification, object: nil)
        await turns()
        check(!pending.showing && AVAudioRecorder.instances.count == before, "late permission and foreground callbacks cannot revive recording after start+end")
        pending.discard()
    }
}
