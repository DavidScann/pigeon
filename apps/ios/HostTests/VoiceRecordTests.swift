import Foundation

@main struct VoiceRecordTests {
    @MainActor private static var assertions = 0
    @MainActor private static var folder: URL!

    @MainActor private static func check(_ value: @autoclosure () -> Bool, _ message: String, line: UInt = #line) {
        assertions += 1
        guard value() else { fatalError("Line \(line): \(message)") }
    }

    @MainActor private static func path() -> URL { folder.appendingPathComponent(UUID().uuidString + ".m4a") }
    private static func exists(_ file: URL) -> Bool { FileManager.default.fileExists(atPath: file.path) }
    @MainActor private static func turns() async { for _ in 0..<20 { await Task.yield() } }

    @MainActor private static func start(_ mode: VoiceRecordState.Mode = .handsFree) -> (Recorder, AVAudioRecorder, URL) {
        let recorder = Recorder(), file = path()
        recorder.start(at: file, mode: mode)
        check(recorder.recording && recorder.showing && !recorder.pending, "recording starts synchronously with permission")
        return (recorder, AVAudioRecorder.instances.last!, file)
    }

    @MainActor static func main() async {
        folder = URL(fileURLWithPath: CommandLine.arguments[1])
        touchRules()
        stateRules()
        recordingAndOwnership()
        await permissionRaces()
        await playbackAndErrors()
        await reviewSeekingAndResume()
        await automaticStops()
        await lifecycle()
        check(AVAudioSession.sharedInstance().requests.isEmpty, "no permission continuations left")
        print("Voice recording: \(assertions) assertions passed (production policy + synthetic Recorder).")
    }

    @MainActor private static func touchRules() {
        var touch = VoiceRecordTouch()
        touch.down()
        check(touch.up() == .tap && !touch.held(), "short press taps without a delayed recording")
        touch.down()
        check(touch.held() && !touch.held(), "hold activates once")
        check(touch.move(towardsStart: 110, up: 0) == .none && touch.leaving, "start-side slide arms cancel")
        check(touch.up() == .discard && touch.up() == .none, "cancel releases once")
        touch.down(); _ = touch.held()
        _ = touch.move(towardsStart: 110, up: 0)
        _ = touch.move(towardsStart: 30, up: 0)
        check(!touch.leaving && touch.up() == .release, "finger can return from cancel")
        touch.down(); _ = touch.held()
        check(touch.move(towardsStart: 96, up: 0) == .none && !touch.leaving, "Android cancel threshold is strictly exceeded")
        check(touch.move(towardsStart: 97, up: 74) == .none && touch.leaving, "diagonal towards trash does not lock")
        check(touch.move(towardsStart: 20, up: 72) == .lock && touch.up() == .none, "up locks and consumes release")
        touch.down(); _ = touch.held()
        check(touch.cancel() == .discard && touch.up() == .none, "system cancellation never sends or taps")
        touch.down(); check(touch.cancel() == .none && !touch.held(), "leaving before hold starts nothing")
        touch.down(); _ = touch.move(towardsStart: 110, up: 0)
        check(!touch.held() && touch.up() == .none, "moving away before hold suppresses tap too")
        touch.down(); _ = touch.held(); touch.ended()
        check(touch.up() == .none, "a limit or interruption consumes the still-held finger")
        touch.down(); _ = touch.held()
        _ = touch.move(towardsStart: -150, up: 0)
        check(!touch.leaving && touch.up() == .release, "moving towards the end does not cancel")
    }

    @MainActor private static func stateRules() {
        var state = VoiceRecordState()
        let first = state.begin(.held)!
        check(state.begin(.handsFree) == nil && state.holding, "only one pending attempt")
        state.clear()
        check(!state.permitted(true, ticket: first, prompted: false), "cancel invalidates permission")
        let second = state.begin(.handsFree)!
        check(first != second && !state.permitted(false, ticket: first, prompted: true) && state.showing, "old denial leaves new attempt alone")
        check(state.permitted(true, ticket: second, prompted: true) && state.started(ticket: second), "tap permission starts one recording")
        check(!state.started(ticket: second) && !state.heard(300, ticket: first) && state.seconds == 0, "stale starts and clock ticks ignored")
        check(!state.heard(2, ticket: second) && !state.heard(-8, ticket: second) && state.seconds == 2, "time stays monotonic while recording")
        check(state.stopped(1.2, ticket: second, valid: true) && state.seconds == 1.2, "final file duration wins over an old meter tick")
        check(state.release(cancelled: false) == .none && state.take() && !state.take(), "review needs explicit one-time send")
        let third = state.begin(.held)!
        check(!state.permitted(true, ticket: third, prompted: true) && !state.showing, "prompted hold never auto-starts")
        for value in [0.0, 0.5, 0.999, 1.0, 299.9, 300, 900, -.infinity, .infinity, .nan] {
            let id = state.begin(.held)!
            _ = state.permitted(true, ticket: id, prompted: false)
            _ = state.started(ticket: id)
            _ = state.heard(value, ticket: id)
            check(state.seconds >= 0 && state.seconds <= 300, "duration is bounded")
            let expected = value.isFinite && value >= 1
            check(state.stopped(value, ticket: id, valid: true, minimum: VoiceRecordState.minimum) == expected, "held minimum duration \(value)")
            state.clear()
        }
        check(VoiceRecordState.bars([]).isEmpty && VoiceRecordState.bars([0, 0]) == [0, 0], "empty and silent waveforms")
        check(VoiceRecordState.bars([-100, 200]) == [0, 100], "waveform values are bounded")
        let bars = VoiceRecordState.bars((0..<3_001).map { $0 % 101 })
        check(bars.count == 64 && bars.allSatisfy { (0...100).contains($0) }, "bounded five-minute waveform")
    }

    @MainActor private static func recordingAndOwnership() {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let (held, hardware, file) = start(.held)
        check(hardware.requestedDuration == 300 && session.active, "hardware has the five-minute cap")
        let count = AVAudioRecorder.instances.count
        held.start(at: path())
        check(AVAudioRecorder.instances.count == count, "duplicate start makes no second recorder")
        hardware.currentTime = 1.3
        let sent = held.released(cancelled: false)
        check(sent?.path == file.path && sent?.shape == [2] && sent?.voice == true && sent?.mime == "audio/mp4", "release sends playable voice metadata")
        check(!held.showing && !session.active && held.finish() == nil, "send ends once and releases audio")
        held.discard()
        check(exists(file), "discard cannot delete a file already handed to outbox")
        try! FileManager.default.removeItem(at: file)

        for seconds in [0.0, 0.5, 0.999] {
            let (recorder, hardware, file) = start(.held)
            hardware.currentTime = seconds
            check(recorder.released(cancelled: false) == nil && !exists(file) && !recorder.showing, "short hold is discarded")
        }
        let (cancel, cancelHardware, cancelledFile) = start(.held)
        cancelHardware.currentTime = 3
        check(cancel.released(cancelled: true) == nil && !exists(cancelledFile) && !cancel.showing, "slide or cancelled touch deletes the file")
        let (locked, lockedHardware, lockedFile) = start(.held)
        locked.lock()
        lockedHardware.currentTime = 2
        check(!locked.holding && locked.released(cancelled: true) == nil && locked.recording, "locked touch loss leaves hands-free recording")
        locked.stop()
        check(locked.reviewing && exists(lockedFile) && !session.active, "stop offers review")
        locked.discard()
        check(!exists(lockedFile) && !locked.showing, "review discard removes file")
        let (quickTap, quickHardware, quickFile) = start()
        quickHardware.currentTime = 0.35
        quickTap.stop()
        check(quickTap.reviewing && exists(quickFile), "Android tap path can review a short successfully finalized clip")
        quickTap.discard()

        for failure in 0..<4 {
            session.failCategory = failure == 0
            session.failActivation = failure == 1
            AVAudioRecorder.failsToInitialize = failure == 2
            AVAudioRecorder.failsToRecord = failure == 3
            let recorder = Recorder(), file = path()
            recorder.start(at: file)
            check(!recorder.showing && !exists(file) && !session.active, "failed start cleans partial file/session: \(failure)")
            (session.failCategory, session.failActivation) = (false, false)
            (AVAudioRecorder.failsToInitialize, AVAudioRecorder.failsToRecord) = (false, false)
        }
    }

    @MainActor private static func permissionRaces() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        session.recordPermission = .undetermined
        let cancelled = Recorder(), cancelledFile = path()
        cancelled.start(at: cancelledFile)
        await turns()
        check(cancelled.pending && session.requests.count == 1, "tap asks permission once")
        cancelled.start(at: path())
        cancelled.discard()
        let fresh = path()
        session.recordPermission = .granted
        cancelled.start(at: fresh)
        let hardware = AVAudioRecorder.instances.last!
        session.answer(false)
        await turns()
        check(cancelled.recording && hardware.url == fresh && exists(fresh), "late denial cannot delete or replace a newer recording")
        cancelled.discard()
        check(!exists(cancelledFile) && !exists(fresh), "cancelled and new file both cleaned")

        session.recordPermission = .undetermined
        let held = Recorder(), heldFile = path()
        let count = AVAudioRecorder.instances.count
        held.start(at: heldFile, mode: .held)
        await turns()
        session.answer(true)
        await turns()
        check(!held.showing && AVAudioRecorder.instances.count == count && !exists(heldFile), "held permission approval arms next press only")

        session.recordPermission = .undetermined
        let tap = Recorder(), tapFile = path()
        tap.start(at: tapFile)
        await turns()
        UIApplication.shared.applicationState = .inactive
        tap.resigned()
        session.answer(true)
        await turns()
        check(tap.pending && !tap.recording, "tap permission waits until foreground is active")
        UIApplication.shared.applicationState = .active
        tap.activated(); tap.activated()
        check(tap.recording && exists(tapFile), "foreground starts pending tap once")
        tap.discard()

        session.recordPermission = .undetermined
        let leaving = Recorder(), leavingFile = path()
        leaving.start(at: leavingFile)
        await turns()
        UIApplication.shared.applicationState = .background
        leaving.backgrounded()
        session.answer(true)
        await turns()
        UIApplication.shared.applicationState = .active
        leaving.activated()
        check(!leaving.showing && !exists(leavingFile), "permission after background never restarts microphone")

        session.recordPermission = .denied
        let denied = Recorder()
        denied.start(at: path())
        check(!denied.showing && !session.active && Toast.messages.last?.contains("Settings") == true, "denial is idle with actionable feedback")
        session.recordPermission = .undetermined
        denied.start(at: path())
        await turns()
        check(denied.finish() == nil && denied.pending, "pending permission cannot send")
        session.answer(false)
        await turns()
        check(!denied.showing && !session.active, "prompt denial clears pending state")
        session.recordPermission = .undetermined
        denied.start(at: path())
        denied.discard() // The permission task has not got its first turn yet.
        await turns()
        check(session.requests.isEmpty, "cancellation before task runs does not display a permission prompt")

        session.recordPermission = .undetermined
        denied.start(at: path(), mode: .held)
        await turns()
        UIApplication.shared.applicationState = .inactive
        denied.resigned()
        session.answer(true)
        await turns()
        UIApplication.shared.applicationState = .active
        denied.activated()
        check(!denied.showing && !session.active, "permission alert cancellation cannot revive a held attempt")
        session.recordPermission = .granted
    }

    @MainActor private static func playbackAndErrors() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let (recorder, hardware, file) = start()
        hardware.currentTime = 5
        recorder.stop()
        check(recorder.reviewing && !recorder.recording && !session.active, "review never holds microphone")
        recorder.togglePlayback()
        let player = AVAudioPlayer.instances.last!
        check(recorder.playing && player.isPlaying && session.category == .playback, "review playback uses playback session")
        recorder.seek(0.4)
        check(player.currentTime == 2 && recorder.position == 2, "review waveform seeks")
        recorder.togglePlayback()
        check(!recorder.playing && !session.active && player.currentTime == 2, "pause preserves position and releases audio")
        recorder.togglePlayback()
        check(recorder.playing && AVAudioPlayer.instances.last === player, "resume uses same recording")
        player.complete()
        await turns()
        check(!recorder.playing && recorder.reviewing && recorder.position == 0 && !session.active, "playback completion returns to review start")
        AVAudioPlayer.failsToPlay = true
        recorder.togglePlayback()
        check(!recorder.playing && recorder.reviewing && exists(file) && !session.active, "playback failure keeps review to retry")
        AVAudioPlayer.failsToPlay = false
        recorder.togglePlayback()
        check(recorder.playing, "playback retry works")
        check(recorder.finish() != nil && !recorder.playing && !session.active && exists(file), "send stops playback and transfers file")
        recorder.discard()
        check(exists(file) && recorder.finish() == nil, "second send/discard cannot reclaim sent audio")
        try! FileManager.default.removeItem(at: file)

        let (failed, oldHardware, oldFile) = start()
        failed.audioRecorderEncodeErrorDidOccur(oldHardware, error: Engine.Refused(code: "encode"))
        await turns()
        check(!failed.showing && !exists(oldFile) && !session.active, "encoding error discards unusable file")
        failed.start(at: path())
        failed.audioRecorderDidFinishRecording(oldHardware, successfully: false)
        await turns()
        check(failed.recording, "old hardware failure cannot stop a new attempt")
        failed.discard()

        let (empty, emptyHardware, emptyFile) = start()
        emptyHardware.isRecording = false
        AVAudioRecorder.lengths[emptyFile] = 5
        try! Data().write(to: emptyFile)
        check(empty.finish() == nil && !exists(emptyFile) && !empty.showing, "empty file cannot be reviewed or sent")
        let (corrupt, corruptHardware, corruptFile) = start()
        corruptHardware.isRecording = false
        AVAudioRecorder.lengths[corruptFile] = .nan
        check(corrupt.finish() == nil && !exists(corruptFile), "invalid file duration cannot enter metadata")

        let (truncated, truncatedHardware, truncatedFile) = start(.held)
        truncatedHardware.currentTime = 4
        try! await Task.sleep(nanoseconds: 160_000_000)
        check(truncated.seconds == 4 && !truncated.levels.isEmpty, "meter samples use actual hardware clock and levels")
        truncatedHardware.currentTime = 0.2
        check(truncated.released(cancelled: false) == nil && !exists(truncatedFile), "short finalized file is refused even after a longer meter reading")
    }

    @MainActor private static func reviewSeekingAndResume() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let (recorder, hardware, file) = start()
        hardware.currentTime = 40
        recorder.stop()
        let before = AVAudioPlayer.instances.count
        recorder.seek(0.25)
        check(recorder.position == 10 && !recorder.playing && !session.active, "unsent review seeks before its first playback")
        check(AVAudioPlayer.instances.count == before, "pre-play seeking needs no audio session or decoder")
        recorder.togglePlayback()
        let first = AVAudioPlayer.instances.last!
        check(first.currentTime == 10 && recorder.playing, "first review playback honors chosen position")
        first.currentTime = 13
        recorder.togglePlayback()
        check(recorder.position == 13 && !recorder.playing && !session.active, "review pause reads actual hardware position")
        recorder.seek(.infinity)
        recorder.seek(.nan)
        check(recorder.position == 13, "nonfinite review seeking is ignored")
        recorder.seek(-1)
        check(recorder.position == 0, "review seeking clamps at start")
        recorder.seek(2)
        check(recorder.position == 40, "review seeking clamps at full length")
        recorder.togglePlayback()
        check(first.currentTime == 0 && recorder.playing, "explicit play from review end restarts")
        first.currentTime = 17
        recorder.interrupted(Notification(name: AVAudioSession.interruptionNotification,
            userInfo: [AVAudioSessionInterruptionTypeKey: NSNumber(value: 1)]))
        check(!recorder.playing && recorder.position == 17 && recorder.reviewing, "review interruption retains playback position")
        recorder.togglePlayback()
        check(first.currentTime == 17 && recorder.playing, "review resumes only on user play at saved position")
        first.currentTime = 21
        first.fail()
        await turns()
        check(!recorder.playing && recorder.position == 21 && recorder.reviewing && !session.active, "review decode error keeps file and position")
        AVAudioPlayer.failsToPlay = true
        recorder.togglePlayback()
        check(!recorder.playing && recorder.position == 21 && exists(file) && !session.active, "failed review retry preserves file and seek")
        AVAudioPlayer.failsToPlay = false
        recorder.togglePlayback()
        let fresh = AVAudioPlayer.instances.last!
        check(fresh !== first && fresh.currentTime == 21 && recorder.playing, "review retry replaces invalid player at saved position")
        recorder.audioPlayerDidFinishPlaying(first, successfully: true)
        recorder.audioPlayerDecodeErrorDidOccur(first, error: nil)
        await turns()
        check(recorder.playing && fresh.isPlaying && recorder.position == 21, "stale review delegates do not reset new playback")

        fresh.currentTime = 0
        fresh.isPlaying = false
        let notices = Toast.messages.count
        try! await Task.sleep(nanoseconds: 160_000_000)
        check(!recorder.playing && recorder.position == 21, "review clock publishes a stopped player before its delegate arrives")
        recorder.audioPlayerDidFinishPlaying(fresh, successfully: true)
        await turns()
        check(recorder.position == 0 && recorder.reviewing && Toast.messages.count == notices, "late natural completion resets review without a false playback error")
        recorder.discard()
        check(!exists(file), "review regression file is cleaned")
    }

    @MainActor private static func automaticStops() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        let (recorder, hardware, file) = start(.held)
        hardware.complete(at: 300)
        await turns()
        check(recorder.reviewing && recorder.seconds == 300 && !session.active, "hardware duration callback finalizes file after clock resets")
        check(recorder.released(cancelled: false) == nil && exists(file), "release after cap never auto-sends")
        recorder.discard()
        let (racing, racingHardware, racingFile) = start(.held)
        racingHardware.currentTime = 300
        check(racing.released(cancelled: false) == nil && racing.reviewing, "release at cap before callback goes to review")
        racing.discard()
        check(!exists(racingFile), "cap review cleans up")

        let (resetClock, resetHardware, resetFile) = start(.held)
        resetHardware.isRecording = false
        resetHardware.currentTime = 0
        AVAudioRecorder.lengths[resetFile] = 300
        check(resetClock.released(cancelled: false) == nil && resetClock.reviewing, "reset hardware clock cannot turn automatic stop into release-to-send")
        resetClock.discard()

        let (ticked, tickHardware, tickFile) = start()
        tickHardware.currentTime = 900
        try! await Task.sleep(nanoseconds: 160_000_000)
        check(ticked.reviewing && ticked.seconds == 300 && !tickHardware.isRecording, "late meter tick clamps and stops at cap")
        ticked.discard()
        check(!exists(tickFile), "timer-driven stop retains no discarded file")
    }

    @MainActor private static func lifecycle() async {
        let session = AVAudioSession.sharedInstance()
        session.reset()
        for held in [true, false] {
            let (recorder, hardware, file) = start(held ? .held : .handsFree)
            hardware.currentTime = 2
            NotificationCenter.default.post(name: UIApplication.willResignActiveNotification, object: nil)
            check(recorder.reviewing && !hardware.isRecording && !session.active, "deactivation stops microphone for either mode")
            check(recorder.released(cancelled: false) == nil, "release after deactivation cannot send")
            NotificationCenter.default.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
            NotificationCenter.default.post(name: UIApplication.didBecomeActiveNotification, object: nil)
            check(!recorder.showing && !exists(file), "background deletes unsent review and foreground starts nothing")
        }
        let began = Notification(name: Notification.Name("interruption"), userInfo: [AVAudioSessionInterruptionTypeKey: NSNumber(value: 1)])
        let ended = Notification(name: Notification.Name("interruption"), userInfo: [AVAudioSessionInterruptionTypeKey: NSNumber(value: 0)])
        let (interrupted, hardware, file) = start(.held)
        hardware.currentTime = 3
        interrupted.interrupted(began)
        interrupted.interrupted(ended)
        check(interrupted.reviewing && !hardware.isRecording && interrupted.released(cancelled: false) == nil, "interruption keeps review with no automatic resume/send")
        interrupted.togglePlayback()
        interrupted.interrupted(began)
        check(!interrupted.playing && interrupted.reviewing && exists(file), "playback interruption preserves review")
        interrupted.discard()
        let (unplugged, plugHardware, plugFile) = start()
        plugHardware.currentTime = 3
        unplugged.routeChanged(Notification(name: Notification.Name("route"), userInfo: [AVAudioSessionRouteChangeReasonKey: NSNumber(value: 2)]))
        check(unplugged.reviewing && !plugHardware.isRecording, "unplugging microphone stops to review")
        unplugged.audioLost()
        check(!unplugged.showing && !exists(plugFile), "audio services reset clears the draft")

        let (taken, takenHardware, takenFile) = start(.held)
        takenHardware.currentTime = 2
        try! session.setCategory(.playAndRecord, mode: .spokenAudio)
        let categoryChanged = Notification(name: Notification.Name("category"), userInfo: [AVAudioSessionRouteChangeReasonKey: NSNumber(value: 3)])
        taken.routeChanged(categoryChanged)
        check(taken.reviewing && !takenHardware.isRecording && session.active, "session takeover stops recording without deactivating new owner")
        taken.discard()
        check(!exists(takenFile) && session.active, "discard after takeover still leaves new audio session active")
        try! session.setActive(false)

        let (same, sameHardware, _) = start()
        same.routeChanged(categoryChanged)
        check(same.recording && sameHardware.isRecording, "own delayed category notification leaves recording running")
        same.discard()

        session.recordPermission = .undetermined
        let waiting = Recorder()
        waiting.start(at: path())
        await turns()
        waiting.interrupted(began)
        session.answer(true)
        await turns()
        check(!waiting.showing && !session.active, "interruption cancels pending permission too")
        session.recordPermission = .granted

        var released: Recorder? = Recorder()
        weak var weakRecorder = released
        let abandoned = path()
        released!.start(at: abandoned)
        check(exists(abandoned), "deinit test created a real temporary file")
        try! await Task.sleep(nanoseconds: 160_000_000)
        released = nil
        await turns()
        check(weakRecorder == nil && !exists(abandoned) && !session.active, "deinit stops hardware and removes unsent file")
    }
}
