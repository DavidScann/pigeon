import Foundation

@main @MainActor struct CallAudioRouteTests {
    static var checks = 0
    static var session: AVAudioSession { .shared }
    static var device: UIDevice { .current }
    static var graph: CallAudioGraph { CallAudioGraph.instances.last! }

    static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: Int = #line) {
        checks += 1
        precondition(value(), "Line \(line): \(message)")
    }
    static func turns() async {
        for _ in 0..<10 { await Task.yield() }
        try? await Task.sleep(nanoseconds: 5_000_000)
    }
    static func eventually(_ message: String, _ predicate: () -> Bool) async {
        for _ in 0..<500 {
            if predicate() { return }
            try? await Task.sleep(nanoseconds: 5_000_000)
        }
        expect(predicate(), message)
    }
    static func reset() {
        session.reset(); device.userInterfaceIdiom = .phone; device.isProximityMonitoringEnabled = false
        CallAudioGraph.instances = []; CallAudioGraph.failures = 0
    }
    static func external(_ input: AVAudioSessionPortDescription = AVAudioSession.buds) {
        session.availableInputs = [AVAudioSession.mic, input]
        session.currentRoute = AVAudioSession.Route(inputs: [input], outputs: [input])
        session.defaultRoute = session.currentRoute
    }
    static var routingEvents: [String] { CallAudioHost.events.filter { $0.hasPrefix("input:") || $0.hasPrefix("override:") } }

    static func main() async throws {
        try await startAndStop()
        try await chooseAndObserve()
        try await inventoryAndDisconnect()
        try await errorsStayRecoverable()
        try await interruptions()
        try await servicesAndRetries()
        try await cancelledAndStaleWork()
        await proximityLeases()
        print("Call audio routes: \(checks) synthetic controller/lifecycle checks passed")
    }

    static func startAndStop() async throws {
        reset()
        let audio = CallAudio()
        expect(!audio.routes.isActive && audio.routes.current == nil, "creating a call opens no audio route")
        audio.speaker(true); audio.chooseRoute("speaker")
        expect(CallAudioHost.events.isEmpty, "pre-consent route controls cannot activate or change audio")
        try await audio.start(handle: 1)
        expect(audio.routes.current?.id == "receiver" && audio.routes.isActive, "startup publishes the actual receiver")
        expect(device.isProximityMonitoringEnabled, "receiver enables UIKit near-ear touch/display protection")
        expect(session.category == .playAndRecord && session.mode == .voiceChat && session.categoryOptions == [.allowBluetoothHFP], "call uses iOS 16 HFP and voice processing configuration")
        expect(routingEvents.isEmpty, "starting audio does not override an existing device")
        let events = CallAudioHost.events
        try await audio.start(handle: 1)
        expect(CallAudioHost.events == events, "starting a running handle is idempotent")
        let playing = graph
        audio.stop()
        expect(!playing.isRunning && !audio.routes.isActive && audio.routes.current == nil, "stop synchronously tears down PCM and clears route UI")
        expect(!device.isProximityMonitoringEnabled, "stop releases receiver monitoring synchronously")
        expect(session.category == .playback && session.mode == .default && session.preferredSampleRate == 44_100 && session.preferredIOBufferDuration == 0.02, "stop restores prior session preferences")
        expect(!session.isActive, "restoring previous preferences never reactivates an interrupted owner")
        let stopIndex = CallAudioHost.events.firstIndex(of: "graph:stop")!
        let inactiveIndex = CallAudioHost.events.firstIndex(of: "inactive")!
        expect(stopIndex < inactiveIndex, "PCM quiesces before deactivation and route restoration")
        let stoppedEvents = CallAudioHost.events
        audio.stop()
        expect(CallAudioHost.events == stoppedEvents, "repeated stop does not disturb the restored audio session")

        reset(); external()
        let headset = CallAudio()
        try await headset.start(handle: 2)
        expect(headset.routes.current?.id == "input:buds" && headset.routes.bluetoothAvailable, "a connected named headset stays active on startup")
        expect(!device.isProximityMonitoringEnabled, "headset does not enable near-ear monitoring")
        let beforeDefault = CallAudioHost.events
        headset.speaker(true); headset.speaker(false)
        expect(CallAudioHost.events == beforeDefault && graph.isRunning, "camera/speaker defaults preserve the active headset and graph")
        headset.chooseRoute("system")
        expect(CallAudioHost.events == beforeDefault && graph.isRunning, "choosing the already-unconstrained system headset is a no-op")
        headset.stop()
    }

    static func chooseAndObserve() async throws {
        reset(); external()
        let audio = CallAudio()
        try await audio.start(handle: 3)
        let old = graph
        audio.chooseRoute("speaker")
        expect(!old.isRunning && audio.routes.current?.id == "speaker", "explicit speaker selection can replace a headset, after stopping old PCM")
        expect(!device.isProximityMonitoringEnabled && audio.routes.bluetoothAvailable, "available Bluetooth and actual speaker are tracked independently")
        expect(session.preferredInput?.uid == "mic" && session.overrideSpeaker, "speaker uses the built-in microphone and public output override")
        await eventually("speaker graph restarts") { CallAudioGraph.instances.count == 2 }
        expect(CallAudioHost.events.filter { $0 == "active" }.count == 1, "a route switch does not reactivate the audio session")
        expect(CallAudioHost.events.filter { $0 == "category:playAndRecord" }.count == 1, "a route switch does not reconfigure the active category")
        let sameEvents = CallAudioHost.events
        audio.chooseRoute("speaker")
        expect(CallAudioHost.events == sameEvents && graph.isRunning, "choosing the actual route is a no-op")
        let fromSpeaker = graph
        audio.chooseRoute("input:buds")
        expect(!fromSpeaker.isRunning && audio.routes.current?.id == "input:buds", "choosing a named headset clears our speaker override")
        expect(!session.overrideSpeaker && session.preferredInput?.uid == "buds", "headset input is selected with setPreferredInput")
        await eventually("headset graph restarts") { CallAudioGraph.instances.count == 3 }
        audio.chooseRoute("receiver")
        expect(audio.routes.current?.id == "receiver" && device.isProximityMonitoringEnabled, "choosing the handset uses receiver near-ear protection")
        await eventually("receiver graph restarts") { CallAudioGraph.instances.count == 4 }
        audio.chooseRoute("system")
        expect(audio.routes.current?.id == "input:buds" && session.preferredInput == nil && !device.isProximityMonitoringEnabled, "system selection releases our input preference to the connected headset")
        await eventually("system graph restarts") { CallAudioGraph.instances.count == 5 }
        let routed = graph
        let beforeNotify = CallAudioHost.events
        session.changed(.override)
        await turns()
        expect(CallAudioHost.events == beforeNotify && routed.isRunning, "a delayed own override notification does not rebuild a working graph")
        audio.stop()

        reset()
        device.userInterfaceIdiom = .pad
        session.currentRoute = AVAudioSession.Route(inputs: [AVAudioSession.mic], outputs: [AVAudioSession.loud])
        session.defaultRoute = session.currentRoute
        let tablet = CallAudio()
        try await tablet.start(handle: 4)
        expect(!tablet.routes.choices.contains { $0.kind == .receiver } && !device.isProximityMonitoringEnabled, "iPad uses speaker without offering a receiver or enabling proximity")
        let tabletEvents = CallAudioHost.events
        tablet.speaker(false)
        expect(tablet.routeError == nil && CallAudioHost.events == tabletEvents, "an audio-call default on iPad never raises an unavailable receiver error")
        tablet.stop()
    }

    static func inventoryAndDisconnect() async throws {
        reset()
        let audio = CallAudio()
        try await audio.start(handle: 5)
        let first = graph
        session.availableInputs = [AVAudioSession.mic, AVAudioSession.buds, AVAudioSession.buds2]
        let before = CallAudioHost.events
        session.changed(.newDeviceAvailable)
        await turns()
        expect(audio.routes.bluetoothAvailable && audio.routes.choices.contains { $0.id == "input:buds2" }, "available named Bluetooth inventory refreshes even when the actual route stays on handset")
        expect(CallAudioHost.events == before && first.isRunning, "an inventory-only notification leaves active PCM and preferences alone")
        expect(audio.routes.current?.id == "receiver" && device.isProximityMonitoringEnabled, "unused connected Bluetooth never turns off receiver protection")

        session.currentRoute = AVAudioSession.Route(inputs: [AVAudioSession.buds2], outputs: [AVAudioSession.buds2])
        session.defaultRoute = session.currentRoute
        let routedBefore = routingEvents
        session.changed(.newDeviceAvailable)
        await turns()
        expect(audio.routes.current?.id == "input:buds2" && !first.isRunning, "system-selected named route is reflected before PCM restarts")
        expect(!device.isProximityMonitoringEnabled, "moving to Bluetooth releases proximity promptly")
        await eventually("new route graph restarts") { CallAudioGraph.instances.count == 2 }
        expect(routingEvents == routedBefore, "a device connection never clears or replays a routing override")

        let second = graph
        session.availableInputs = [AVAudioSession.mic]
        session.currentRoute = AVAudioSession.Route(inputs: [AVAudioSession.mic], outputs: [AVAudioSession.ear])
        session.defaultRoute = session.currentRoute
        session.changed(.oldDeviceUnavailable)
        await turns()
        expect(audio.routes.current?.id == "receiver" && !audio.routes.bluetoothAvailable && device.isProximityMonitoringEnabled, "disconnect clears stale headset availability and protects actual handset audio")
        expect(!second.isRunning, "disconnect quiesces old-format PCM")
        await eventually("unplugged route graph restarts") { CallAudioGraph.instances.count == 3 }
        expect(routingEvents == routedBefore, "unplugging does not replay a stale video speaker default")
        let stable = CallAudioHost.events
        audio.chooseRoute("input:buds2")
        expect(audio.routeError != nil && CallAudioHost.events == stable && graph.isRunning, "a stale picker item is rejected before it can disrupt active audio")
        audio.clearRouteError()
        expect(audio.routeError == nil, "route errors can be dismissed without affecting the call")
        audio.stop()

        reset(); external(AVAudioSession.wire)
        let wired = CallAudio()
        try await wired.start(handle: 6)
        let wireEvents = CallAudioHost.events
        wired.chooseRoute("receiver")
        expect(wired.routeError != nil && CallAudioHost.events == wireEvents, "a receiver choice cannot claim to bypass a wired output")
        expect(wired.routes.current?.name == "Wired headset" && !device.isProximityMonitoringEnabled, "wired device name is actual and needs no handset protection")
        wired.stop()
    }

    static func errorsStayRecoverable() async throws {
        reset(); external()
        let audio = CallAudio()
        try await audio.start(handle: 7)
        session.failNext = "override:speaker"
        audio.chooseRoute("speaker")
        expect(audio.routeError != nil && audio.lastError == nil && audio.routes.isActive, "route selection failures are recoverable and never terminate a call")
        expect(audio.routes.current?.id == "input:buds" && session.preferredInput == nil, "a failed two-step choice restores its previous input")
        await eventually("graph recovers from rejected choice") { CallAudioGraph.instances.count == 2 }
        expect(graph.isRunning, "the original audio route continues after rollback")
        audio.chooseRoute("speaker")
        expect(audio.routeError == nil && audio.routes.current?.id == "speaker", "a later explicit selection can recover")
        await eventually("successful retry restarts graph") { CallAudioGraph.instances.count == 3 }
        session.failNext = "input:buds"
        audio.chooseRoute("input:buds")
        expect(audio.routes.current?.id == "speaker" && session.overrideSpeaker && audio.routeError != nil, "input failure preserves the preceding speaker selection")
        await eventually("input failure graph restarts") { CallAudioGraph.instances.count == 4 }
        audio.stop()

        reset(); external()
        let delayed = CallAudio()
        try await delayed.start(handle: 8)
        session.acceptsInput = false
        delayed.chooseRoute("receiver")
        expect(delayed.routes.current?.id == "input:buds" && session.preferredInput?.uid == "mic", "a pending input request never moves the current-route checkmark early")
        await eventually("unfulfilled request produces a recoverable explanation") { delayed.routeError != nil }
        expect(delayed.lastError == nil && delayed.routes.isActive && graph.isRunning, "an iOS-rejected route request leaves the call live")
        delayed.chooseRoute("receiver")
        delayed.chooseRoute("input:buds")
        await turns()
        expect(delayed.routeError == nil && delayed.routes.current?.id == "input:buds", "selecting the actual route cancels an older pending request")
        session.acceptsInput = true
        delayed.chooseRoute("receiver")
        expect(delayed.routes.current?.id == "receiver" && device.isProximityMonitoringEnabled, "a stale preferredInput must not prevent an explicit retry from moving the actual route")
        delayed.stop()
    }

    static func interruptions() async throws {
        reset()
        let audio = CallAudio()
        try await audio.start(handle: 9)
        let playing = graph
        session.interrupt(true)
        await turns()
        expect(!playing.isRunning && audio.routes.isInterrupted && !audio.routes.isActive, "interruption stops PCM and disables route controls")
        expect(!device.isProximityMonitoringEnabled, "interrupted receiver audio releases our proximity lease")
        let pausedEvents = CallAudioHost.events
        audio.chooseRoute("speaker"); audio.speaker(true)
        expect(CallAudioHost.events == pausedEvents, "route controls cannot reactivate interrupted audio")
        external()
        session.changed(.newDeviceAvailable)
        await turns()
        expect(CallAudioHost.events == pausedEvents && audio.routes.current?.id == "input:buds", "route notifications during interruption only refresh actual device state")
        session.interrupt(false)
        await eventually("allowed interruption resumes") { CallAudioGraph.instances.count == 2 }
        expect(audio.routes.isActive && !audio.routes.isInterrupted && audio.routes.current?.id == "input:buds", "resume preserves the actual connected route")
        expect(!device.isProximityMonitoringEnabled && routingEvents.isEmpty, "resume neither enables headset proximity nor forces an old receiver/speaker request")
        let resumedEvents = CallAudioHost.events
        session.interrupt(false, resume: false)
        await turns()
        expect(CallAudioHost.events == resumedEvents && audio.routes.isActive, "duplicate interruption endings cannot kill resumed audio")
        session.interrupt(true)
        await turns()
        session.interrupt(false, resume: false)
        await eventually("nonresumable interruption closes audio") { audio.lastError != nil }
        expect(!audio.routes.isActive && !graph.isRunning && !session.isActive, "nonresumable interruption safely shuts down")
        expect(!device.isProximityMonitoringEnabled, "fatal interruption never leaves proximity enabled")
        audio.stop()
    }

    static func servicesAndRetries() async throws {
        reset(); external()
        session.preferredInput = AVAudioSession.buds
        let audio = CallAudio()
        try await audio.start(handle: 10)
        audio.chooseRoute("speaker")
        await eventually("speaker starts before service loss") { CallAudioGraph.instances.count == 2 }
        let playing = graph
        session.post(AVAudioSession.mediaServicesWereLostNotification)
        await turns()
        expect(!playing.isRunning && !audio.routes.isActive && !device.isProximityMonitoringEnabled, "media service loss stops audio without retaining near-ear monitoring")
        let lostEvents = CallAudioHost.events
        audio.chooseRoute("input:buds")
        expect(CallAudioHost.events == lostEvents, "route controls cannot use lost media services")
        session.category = .playback; session.mode = .default; session.categoryOptions = []
        session.preferredInput = nil; session.overrideSpeaker = false
        external()
        session.post(AVAudioSession.mediaServicesWereResetNotification)
        await eventually("reset media services rebuild") { CallAudioGraph.instances.count == 3 }
        expect(audio.routes.isActive && audio.routes.current?.id == "input:buds", "media reset reconfigures call audio while preserving the system's current device")
        expect(routingEvents.filter { $0 == "override:speaker" }.count == 1, "media reset never replays the old speaker override")
        let activations = CallAudioHost.events.filter { $0 == "active" }.count
        let beforeReset = CallAudioGraph.instances.count
        session.isActive = false
        session.post(AVAudioSession.mediaServicesWereResetNotification)
        await eventually("media reset without a loss notification recovers") { CallAudioGraph.instances.count > beforeReset }
        expect(session.isActive && CallAudioHost.events.filter { $0 == "active" }.count == activations + 1, "a standalone media reset reactivates the audio session")
        expect(audio.routes.current?.id == "input:buds" && audio.routes.isActive, "standalone reset preserves the current headset")
        audio.stop()
        expect(session.preferredInput?.uid == "buds", "stop restores the pre-call preferred input when still connected")

        reset()
        let retry = CallAudio()
        try await retry.start(handle: 11)
        CallAudioGraph.failures = 3
        external()
        session.changed(.newDeviceAvailable)
        await eventually("bounded graph retries report failure") { retry.lastError != nil }
        expect(CallAudioGraph.failures == 0 && !retry.routes.isActive && !graph.isRunning, "exactly three failed rebuild attempts close the old graph and call audio")
        expect(!session.isActive && !device.isProximityMonitoringEnabled, "failed recovery restores audio session and proximity")
        retry.stop()
    }

    static func cancelledAndStaleWork() async throws {
        reset()
        session.recordPermission = .denied
        let denied = CallAudio()
        do { try await denied.start(handle: 12); preconditionFailure("denied microphone started") } catch {}
        expect(CallAudioHost.events.isEmpty && !denied.routes.isActive && denied.lastError != nil, "denied microphone does not configure/deactivate anyone else's audio")
        expect(!device.isProximityMonitoringEnabled, "denied microphone does not enable proximity")
        denied.stop()

        reset()
        session.recordPermission = .undetermined
        let late = CallAudio()
        let request = Task { try await late.start(handle: 13) }
        await eventually("permission request is waiting") { session.permissionReply != nil }
        late.stop()
        let reply = session.permissionReply!
        session.permissionReply = nil
        reply(true)
        do { try await request.value; preconditionFailure("stale permission started a call") } catch {}
        expect(CallAudioHost.events.isEmpty && !late.routes.isActive, "late permission completion cannot configure a stopped call")

        reset()
        let audio = CallAudio()
        try await audio.start(handle: 14)
        let retired = graph
        external()
        session.changed(.newDeviceAvailable)
        await turns()
        audio.stop()
        let stoppedCount = CallAudioGraph.instances.count
        try? await Task.sleep(nanoseconds: 120_000_000)
        expect(CallAudioGraph.instances.count == stoppedCount && !audio.routes.isActive, "a delayed route rebuild cannot restart stopped PCM")
        try await audio.start(handle: 15)
        retired.failed(AVAudioSession.SyntheticFailure())
        await turns()
        expect(audio.routes.isActive && audio.lastError == nil && graph.handle == 15 && graph.isRunning, "late callbacks from the prior graph cannot stop a replacement call")
        let beforeDeactivation = CallAudioHost.events
        session.changed(.categoryChange)
        await turns()
        expect(CallAudioHost.events == beforeDeactivation, "a delayed category notification with the correct session and route is harmless")
        let configuredCount = CallAudioGraph.instances.count
        session.categoryOptions = []
        session.changed(.categoryChange)
        await eventually("call options recover after an external configuration change") { CallAudioGraph.instances.count > configuredCount }
        expect(session.categoryOptions == [.allowBluetoothHFP] && audio.routes.isActive, "a category notification also validates the HFP call options")
        audio.stop()

        reset()
        var release: CallAudio? = CallAudio()
        try await release!.start(handle: 16)
        let retiring = graph
        release = nil
        await turns()
        expect(!retiring.isRunning && !session.isActive && !device.isProximityMonitoringEnabled, "deinit closes PCM, restores the session and releases proximity")
    }

    static func proximityLeases() async {
        reset()
        let old = CallRouteProximity()
        let next = CallRouteProximity()
        old.update(true)
        expect(device.isProximityMonitoringEnabled, "near-ear lease enables monitoring")
        next.update(true)
        old.update(false)
        expect(device.isProximityMonitoringEnabled, "retired call cannot disable the newer call's receiver protection")
        next.update(false)
        expect(!device.isProximityMonitoringEnabled, "the current owner restores the original disabled state")
        device.isProximityMonitoringEnabled = true
        old.update(true); old.update(false)
        expect(device.isProximityMonitoringEnabled, "pre-existing proximity ownership is preserved")
        device.isProximityMonitoringEnabled = false
        var abandoned: CallRouteProximity? = CallRouteProximity()
        abandoned?.update(true)
        abandoned = nil
        next.update(true)
        await turns()
        expect(device.isProximityMonitoringEnabled, "an old deinit's scheduled cleanup cannot release a new receiver lease")
        next.update(false)
        expect(!device.isProximityMonitoringEnabled, "late cleanup never loses the original baseline")
    }
}
