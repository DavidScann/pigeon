import Foundation

@MainActor @main struct CallFeedbackIntegrationTests {
    private static var checks = 0
    private static func check(_ value: @autoclosure () -> Bool, _ message: String) { checks += 1; precondition(value(), message) }
    static func main() {
        player(); fallback(); observer(); lifecycle(); accountChanges()
        print("CallFeedback: \(checks) production-player/observer checks passed with synthetic frameworks")
    }

    private static func player() {
        FeedbackHardware.reset()
        let player = CallFeedbackPlayer()
        check(player.start(.incoming), "incoming prepared")
        let url = FeedbackHardware.sounds.values.first!
        player.pulseIncoming()
        check(FeedbackHardware.events.suffix(2) == ["sound:play", "vibrate"], "sound and haptic requested once")
        FeedbackHardware.silent = true
        player.pulseIncoming()
        check(FeedbackHardware.events.suffix(2) == ["sound:muted", "vibrate"], "UI-sound property preserves silent-mode semantics")
        FeedbackHardware.haptics = false
        player.pulseIncoming()
        check(FeedbackHardware.events.last == "vibration:disabled", "user haptic preference remains system-owned")
        player.stop()
        check(FeedbackHardware.sounds.isEmpty && !FileManager.default.fileExists(atPath: url.path), "stop releases ID and local WAV")
        let stopped = FeedbackHardware.events.count
        player.pulseIncoming(); player.stop()
        check(FeedbackHardware.events.count == stopped, "post-stop pulse/stop harmless")
        check(player.start(.ringback), "ringback starts")
        check(FeedbackHardware.loopCount == -1 && FeedbackHardware.volume > 0 && FeedbackHardware.volume < 1, "moderate ringback loops PCM cadence")
        let during = FeedbackHardware.events.count
        player.pulseIncoming()
        check(FeedbackHardware.events.count == during, "ringback never vibrates")
        player.stop()
        check(FeedbackHardware.events.last == "ringback:stop", "ringback stopped synchronously")
        do {
            let temporary = CallFeedbackPlayer()
            check(temporary.start(.incoming), "lifetime alert prepared")
        }
        check(FeedbackHardware.sounds.isEmpty, "deallocation also disposes system sound")
        let other = CallFeedbackPlayer()
        check(player.start(.incoming) && other.start(.incoming), "independent player resources prepared")
        let urls = Array(FeedbackHardware.sounds.values)
        check(urls.count == 2 && Set(urls).count == 2, "temporary WAV names interpolate a unique UUID")
        player.stop()
        check(FeedbackHardware.sounds.count == 1 && FileManager.default.fileExists(atPath: FeedbackHardware.sounds.values.first!.path),
              "disposing one player cannot delete another player's alert file")
        other.stop()
    }

    private static func fallback() {
        for failingProperty in [false, true] {
            FeedbackHardware.reset()
            FeedbackHardware.createFails = !failingProperty; FeedbackHardware.settingsFail = failingProperty
            let player = CallFeedbackPlayer()
            check(player.start(.incoming), "sound failure keeps haptics available")
            player.pulseIncoming()
            check(FeedbackHardware.events.last == "vibrate" && FeedbackHardware.sounds.isEmpty, "vibration fallback has no unconfigured sound ID")
            check(!FeedbackHardware.events.contains("ringback:create"), "incoming failure never falls back to media playback")
            player.stop()
        }
        FeedbackHardware.reset()
        let player = CallFeedbackPlayer(directory: URL(fileURLWithPath: "/nonexistent/synthetic-call-feedback-folder"))
        check(player.start(.incoming), "unwritable WAV still allows haptics")
        player.pulseIncoming(); player.stop()
        check(FeedbackHardware.events == ["vibrate"], "no sound-file side effects on write failure")
        for throwsError in [false, true] {
            FeedbackHardware.reset()
            FeedbackHardware.playerThrows = throwsError; FeedbackHardware.playerPlays = false
            check(!player.start(.ringback), "ringback initialization/playback failure handled")
            player.stop()
            check(FeedbackHardware.sounds.isEmpty && !FeedbackHardware.events.contains("vibrate"), "ringback failure stays quiet")
        }
    }

    private static func observer() {
        FeedbackHardware.reset()
        let model = Model(), calls = Calls(), observer = CallFeedbackObserver()
        let call = CallSession(origin: model.origin, incoming: true)
        calls.current = call
        observer.attach(calls: calls, model: model)
        check(FeedbackHardware.events.isEmpty, "attach before visibility never rings")
        observer.visibility(foreground: true, unlocked: true)
        check(FeedbackHardware.events.filter { $0 == "vibrate" }.count == 1, "current foreground incoming call rings")
        let count = FeedbackHardware.events.count
        calls.presented = nil
        calls.waiting = CallWaitingOffer(origin: model.origin, ring: CallRing(["call_token":"aaaa", "call_until_ms":Date().addingTimeInterval(60).timeIntervalSince1970 * 1_000])!)
        calls.presented = call
        check(FeedbackHardware.events.count == count, "waiting/minimize/restore never produce a second ring")
        call.answering = true
        check(FeedbackHardware.events.last == "sound:dispose", "willSet Answer stops feedback immediately")
        call.accepted = true; call.phase = .connecting; call.answering = false
        check(FeedbackHardware.sounds.isEmpty, "accepted incoming call cannot ring again")
        let other = CallSession(origin: model.origin, incoming: true)
        calls.current = other
        check(!FeedbackHardware.sounds.isEmpty, "replacement subscribes to its current state")
        let beforeOldPublication = FeedbackHardware.events.count
        call.phase = .ended("old call")
        check(FeedbackHardware.events.count == beforeOldPublication, "old call subscription was cancelled")
        calls.current = nil
        check(FeedbackHardware.sounds.isEmpty, "current removal stops alert")
        let outgoing = CallSession(origin: model.origin, incoming: false)
        calls.current = outgoing
        let beforeRoute = FeedbackHardware.events.count
        outgoing.audio.routes = FeedbackRoutes(isActive: true)
        check(FeedbackHardware.events.count == beforeRoute + 2 && FeedbackHardware.events.last == "ringback:play", "ringback waits for real call audio availability")
        outgoing.audio.routes = FeedbackRoutes(isActive: true, isInterrupted: true)
        check(FeedbackHardware.events.last == "ringback:stop", "interrupted call audio immediately stops ringback")
        outgoing.audio.routes = FeedbackRoutes(isActive: true)
        check(FeedbackHardware.events.last == "ringback:play", "ringing resumes only after voice audio is usable")
        outgoing.phase = .talking
        check(FeedbackHardware.events.last == "ringback:stop", "willSet remote answer stops ringback")
        let duringTalking = FeedbackHardware.events.count
        calls.waiting = nil
        calls.waiting = CallWaitingOffer(origin: model.origin, ring: CallRing(["call_token":"bbbb", "call_until_ms":Date().addingTimeInterval(60).timeIntervalSince1970 * 1_000])!)
        check(FeedbackHardware.events.count == duringTalking, "waiting offer during an accepted call remains silent")
        observer.detach()
        let detached = FeedbackHardware.events.count
        outgoing.phase = .ringing; model.hidden = true
        check(FeedbackHardware.events.count == detached, "detach cancels all model/call subscriptions")
    }

    private static func lifecycle() {
        let notifications: [(Notification.Name, Notification.Name)] = [
            (UIApplication.willResignActiveNotification, UIApplication.didBecomeActiveNotification),
            (UIApplication.didEnterBackgroundNotification, UIApplication.didBecomeActiveNotification),
            (UIApplication.protectedDataWillBecomeUnavailableNotification, UIApplication.protectedDataDidBecomeAvailableNotification),
            (AVAudioSession.mediaServicesWereLostNotification, AVAudioSession.mediaServicesWereResetNotification)
        ]
        for (stop, resume) in notifications {
            FeedbackHardware.reset()
            let model = Model(), calls = Calls(), observer = CallFeedbackObserver()
            calls.current = CallSession(origin: model.origin, incoming: true)
            observer.attach(calls: calls, model: model); observer.visibility(foreground: true, unlocked: true)
            FeedbackNotifications.send(stop)
            check(FeedbackHardware.sounds.isEmpty, "lifecycle stop \(stop.rawValue)")
            FeedbackNotifications.send(resume)
            check(!FeedbackHardware.sounds.isEmpty, "eligible foreground recovery \(resume.rawValue)")
            observer.visibility(foreground: false, unlocked: true)
            FeedbackNotifications.send(resume)
            check(FeedbackHardware.sounds.isEmpty, "notification cannot override scene gate")
            observer.detach()
        }
        FeedbackHardware.reset()
        let model = Model(), calls = Calls(), observer = CallFeedbackObserver()
        calls.current = CallSession(origin: model.origin, incoming: true)
        observer.attach(calls: calls, model: model); observer.visibility(foreground: true, unlocked: true)
        FeedbackNotifications.send(AVAudioSession.interruptionNotification, info: [AVAudioSessionInterruptionTypeKey: NSNumber(value: 1)])
        check(FeedbackHardware.sounds.isEmpty, "system audio interruption stops alert")
        observer.visibility(foreground: true, unlocked: false)
        FeedbackNotifications.send(AVAudioSession.interruptionNotification, info: [AVAudioSessionInterruptionTypeKey: NSNumber(value: 0)])
        check(FeedbackHardware.sounds.isEmpty, "audio interruption end cannot override lock gate")
        observer.detach()
    }

    private static func accountChanges() {
        for change in ["hidden", "busy", "expired", "account", "signedOut", "session", "inbox", "demo"] {
            FeedbackHardware.reset()
            let model = Model(), calls = Calls(), observer = CallFeedbackObserver()
            calls.current = CallSession(origin: model.origin, incoming: true)
            observer.attach(calls: calls, model: model); observer.visibility(foreground: true, unlocked: true)
            switch change {
            case "hidden": model.hidden = true
            case "busy": model.accountBusy = true
            case "expired": model.expired = true
            case "account": model.account = "other"
            case "signedOut": model.account = nil
            case "session": model.session = 4; observer.visibility(foreground: true, unlocked: true)
            case "inbox": model.inbox = "other"; observer.visibility(foreground: true, unlocked: true)
            default: model.demo = true; observer.visibility(foreground: true, unlocked: true)
            }
            check(FeedbackHardware.sounds.isEmpty, "account/privacy change stops immediately: \(change)")
            observer.detach()
        }
    }
}
