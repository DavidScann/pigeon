#if os(iOS)
import AVFoundation
import SwiftUI
#else
import Foundation
#endif

@MainActor final class CallSession: ObservableObject, Identifiable {
    struct Person: Identifiable {
        let id, name: String
        let muted, ringing: Bool
    }
    let id = UUID()
    let origin: CallOrigin
    let spot: Spot
    let title: String
    let group, incoming: Bool
    let token: String?
    let until: Date?
    let offeredVideo: Bool
    @Published fileprivate(set) var phase: CallPhase
    @Published fileprivate(set) var muted = false
    @Published fileprivate(set) var speaker = false
    @Published fileprivate(set) var camera = false
    @Published fileprivate(set) var remoteCamera = false
    @Published fileprivate(set) var participants: [Person] = []
    @Published fileprivate(set) var members: [Info.Member] = []
    @Published fileprivate(set) var notice: String?
    @Published fileprivate(set) var connectedAt: Date?
    @Published fileprivate(set) var answering = false
    @Published fileprivate(set) var supported = true
    @Published fileprivate(set) var inviting = false
    @Published fileprivate(set) var refreshingInvitees = false
    @Published fileprivate(set) var invited: Set<String> = []
    let audio = CallAudio()
    let video = CallVideo()
    fileprivate var handle: UInt64 = 0
    fileprivate(set) var accepted = false
    fileprivate var acknowledged = false
    fileprivate var peer = ""
    fileprivate var monitor: Task<Void, Never>?
    fileprivate var listener: Task<Void, Never>?
    fileprivate var cameraRevision = 0
    fileprivate var videoStarted = false
    fileprivate var confirmations: Set<UUID> = []

    init(origin: CallOrigin, spot: Spot, title: String, group: Bool, video: Bool, ring: CallRing? = nil) {
        self.origin = origin; self.spot = spot; self.title = title; self.group = group
        offeredVideo = video; incoming = ring != nil; token = ring?.token; until = ring?.until
        phase = ring == nil ? .preparing : .incoming
    }

    var canControl: Bool { accepted && handle != 0 && !phase.ended }
    var canInvite: Bool { canControl && group && phase == .talking && !inviting && !refreshingInvitees }
    var candidates: [Info.Member] {
        var seen = Set(participants.map(\.id)).union(invited).union([origin.account])
        return members.filter { CallInvitePolicy.identifier($0.id) && seen.insert($0.id).inserted }
    }
}

/// One call owned by the signed-in Model; presentation never owns its lifetime.
@MainActor final class Calls: ObservableObject {
    @Published private(set) var current: CallSession?
    @Published private(set) var presented: CallSession?
    @Published private(set) var waiting: CallWaitingOffer?
    private weak var owner: Model?
    private var resolving: Task<Void, Never>?
    private var ringing: CallRing.Key?
    private var heard: Set<CallRing.Key> = []
    private var waitingExpiry: Task<Void, Never>?
    private let now: () -> Date
    private var audioObserver: NSObjectProtocol?

    var active: Bool { current.map { !$0.phase.ended } ?? false }

    init(now: @escaping () -> Date = Date.init) {
        self.now = now
        audioObserver = NotificationCenter.default.addObserver(forName: CallAudio.failedNotification, object: nil, queue: nil) { [weak self] note in
            let handle = (note.userInfo?["handle"] as? NSNumber)?.uint64Value
            Task { @MainActor [weak self] in
                guard let self, let call = self.current, call.handle == handle, !call.phase.ended else { return }
                self.terminate(call, "Call audio stopped. Check the microphone or try Messenger.")
            }
        }
    }

    deinit {
        resolving?.cancel(); waitingExpiry?.cancel()
        if let audioObserver { NotificationCenter.default.removeObserver(audioObserver) }
    }

    static func origin(_ model: Model) -> CallOrigin? {
        guard !model.demo, !model.expired, !model.accountBusy, let account = model.account, let session = model.session, !model.inbox.isEmpty else { return nil }
        return CallOrigin(account: account, inbox: model.inbox, session: session)
    }

    private func valid(_ call: CallSession) -> Bool {
        guard current === call, !call.phase.ended, let owner else { return false }
        return Self.origin(owner) == call.origin
    }

    private func interactive(_ call: CallSession) -> Bool { valid(call) && owner?.hidden == false }

    /// Only called by the confirmation's affirmative action. origin is frozen when it was shown.
    func start(model: Model, spot: Spot, info: Info, video: Bool, origin: CallOrigin?) async {
        guard !active else { Toast.say("End the current call first."); return }
        guard let origin, Self.origin(model) == origin, !model.hidden else { Toast.say("Sign in and unlock Pigeon to call."); return }
        owner = model
        resolving?.cancel(); resolving = nil; ringing = nil
        clearWaiting()
        let call = CallSession(origin: origin, spot: spot, title: info.title, group: info.plainGroup, video: video)
        current = call; presented = call
        do {
            let fresh = Info(try await model.ask("info", in: spot.id))
            guard valid(call) else { terminate(call, "Call cancelled"); return }
            guard !fresh.held, !fresh.blocked, !fresh.restricted,
                  call.group ? fresh.plainGroup && !video : fresh.single else { throw CallBridgeError(code: "unsupported") }
            call.members = fresh.members
            try await preparePermissions(video: video)
            guard valid(call), !model.hidden else { terminate(call, "Call cancelled"); return }
            let fields = try await fields(for: call, model: model, info: fresh, placing: true, video: video)
            guard valid(call), !model.hidden else { terminate(call, "Call cancelled"); return }
            let reply = try await CallBridge.ask(fields)
            guard let handle = (reply["handle"] as? NSNumber)?.uint64Value, handle != 0 else { throw CallBridgeError(code: "answer") }
            guard valid(call) else { CallBridge.end(handle); return }
            call.handle = handle; call.accepted = true; call.phase = .connecting
            watch(call)
            try await media(call, camera: video)
        } catch { fail(call, error) }
    }

    /// Feed each session status here, including status without a ring, to retire ended offers.
    func receive(status: Row, model: Model) {
        let date = now(), origin = Self.origin(model)
        let ring = CallRing(status, now: date)
        // Retain token history for this signed-in session, even if a delayed status extends expiry.
        heard = heard.filter { $0.origin == origin }
        if let call = current, origin != call.origin { stop(); return }
        if let call = current, !call.phase.ended {
            if call.incoming, !call.accepted {
                if ring?.token == call.token { return }
                terminate(call, "Call ended or answered on another device")
            } else {
                updateWaiting(ring, for: call)
                return
            }
        }
        clearWaiting()
        guard let ring, let origin else {
            resolving?.cancel(); resolving = nil; ringing = nil
            return
        }
        let stamp = ring.key(in: origin)
        guard !heard.contains(stamp), ringing != stamp else { return }
        // Remember even cancelled lookups: a replay must not resurrect an offer that ended.
        heard.insert(stamp)
        if current?.phase.ended == true { current = nil; presented = nil }
        owner = model; ringing = stamp
        resolving?.cancel()
        resolving = Task { [weak self, weak model] in
            guard let self, let model else { return }
            defer { if ringing == stamp { ringing = nil; resolving = nil } }
            var info: Info?
            if !ring.thread.isEmpty, let row = try? await model.ask("info", in: ring.thread) { info = Info(row) }
            guard !Task.isCancelled, Self.origin(model) == origin, current == nil, ringing == stamp, ring.until > now() else { return }
            if let info, info.held || info.blocked || info.restricted { return }
            // Unknown callers keep the external route and never open a native call speculatively.
            let title = info?.title ?? "Messenger caller"
            let spot = Spot(id: ring.thread, name: title, encrypted: info?.encrypted ?? false, group: info?.group ?? false)
            let call = CallSession(origin: origin, spot: spot, title: title, group: info?.plainGroup ?? false, video: ring.video, ring: ring)
            call.members = info?.members ?? []
            call.supported = info.map { !$0.held && !$0.blocked && !$0.restricted && ($0.single || $0.plainGroup) } ?? false
            current = call; presented = call
            watch(call)
            if call.supported, !call.group, let info { listen(call, model: model, info: info) }
        }
    }

    private func updateWaiting(_ ring: CallRing?, for call: CallSession) {
        guard let ring else { clearWaiting(); return }
        guard ring.token != call.token else { expireOffers(); return }
        let stamp = ring.key(in: call.origin)
        if let offer = waiting, offer.ring.token == ring.token {
            // Repeated status cannot extend a waiting offer beyond its original expiry.
            if ring.until < offer.ring.until { waiting = CallWaitingOffer(origin: call.origin, ring: ring) }
            expireOffers()
            return
        }
        guard !heard.contains(stamp) else { return }
        clearWaiting()
        heard.insert(stamp)
        waiting = CallWaitingOffer(origin: call.origin, ring: ring)
        waitingExpiry = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, waiting?.ring.key(in: call.origin) == stamp else { return }
                expireOffers()
                guard waiting != nil else { return }
                do { try await Task.sleep(nanoseconds: 250_000_000) } catch { return }
            }
        }
    }

    /// Also used after foregrounding; expiry never answers, declines or promotes a waiting call.
    func expireOffers() {
        if let waiting, !waiting.isCurrent(in: owner.flatMap(Self.origin), at: now()) || !active { clearWaiting() }
    }

    private func clearWaiting() {
        waitingExpiry?.cancel(); waitingExpiry = nil; waiting = nil
    }

    private func listen(_ call: CallSession, model: Model, info: Info) {
        call.listener = Task { [weak self, weak call, weak model] in
            guard let self, let call, let model else { return }
            do {
                let fields = try await fields(for: call, model: model, info: info, placing: false, video: false)
                guard valid(call) else { return }
                let reply = try await CallBridge.ask(fields)
                guard let handle = (reply["handle"] as? NSNumber)?.uint64Value, handle != 0 else { throw CallBridgeError(code: "answer") }
                guard valid(call) else { CallBridge.end(handle); return }
                call.handle = handle
                watch(call)
            } catch {
                guard valid(call) else { return }
                call.supported = false; call.notice = "Answer this call in Messenger."
                watch(call)
            }
        }
    }

    func answer(_ call: CallSession, camera: Bool) async {
        guard valid(call), call.incoming, !call.accepted, !call.answering,
              let model = owner, !model.hidden, (call.until ?? .distantPast) > now() else { return }
        guard call.supported else { await external(); return }
        call.answering = true
        defer { call.answering = false }
        do {
            try await preparePermissions(video: camera && !call.group)
            guard valid(call), !model.hidden, (call.until ?? .distantPast) > now() else { return }
            if call.group {
                let fresh = Info(try await model.ask("info", in: call.spot.id))
                guard valid(call), fresh.plainGroup, !fresh.held, !fresh.blocked, !fresh.restricted else { throw CallBridgeError(code: "unsupported") }
                let fields = try await fields(for: call, model: model, info: fresh, placing: true, video: false)
                guard valid(call), !model.hidden else { return }
                let reply = try await CallBridge.ask(fields)
                guard let handle = (reply["handle"] as? NSNumber)?.uint64Value, handle != 0 else { throw CallBridgeError(code: "answer") }
                guard valid(call) else { CallBridge.end(handle); return }
                call.handle = handle
            } else {
                await call.listener?.value
                guard valid(call), call.handle != 0, call.supported, !model.hidden else { return }
                _ = try await CallBridge.ask(["op":"answer", "handle":call.handle, "consent":true])
            }
            guard valid(call) else { return }
            call.accepted = true; call.phase = .connecting
            took(call, declined: false)
            watch(call)
            try await media(call, camera: camera && !call.group)
        } catch { fail(call, error) }
    }

    private func fields(for call: CallSession, model: Model, info: Info, placing: Bool, video: Bool) async throws -> Row {
        guard valid(call), Self.origin(model) == call.origin, let cookies = Vault.read(.session) else { throw CallBridgeError(code: "wrong_account") }
        if call.group {
            return ["op":"enter", "account":call.origin.account, "cookies":cookies, "group":call.spot.id, "video":false, "consent":placing]
        }
        let target = try await model.ask("peer", in: call.spot.id)
        guard valid(call), !target.flag("itself"), let peer = target.words("peer"), peer != call.origin.account,
              let key = Vault.read(.chatKey) else { throw CallBridgeError(code: "unsupported") }
        call.peer = peer
        return ["op":"open", "inbox":call.origin.inbox, "account":call.origin.account, "cookies":cookies,
                "key":key, "peer":peer, "calls":placing ? video as Any : NSNull(), "consent":placing]
    }

    private func preparePermissions(video: Bool) async throws {
        let microphone: Bool = await withCheckedContinuation { next in
            AVAudioSession.sharedInstance().requestRecordPermission { next.resume(returning: $0) }
        }
        guard microphone else { throw CallBridgeError(code: "microphone") }
        if video {
            let camera = await AVCaptureDevice.requestAccess(for: .video)
            guard camera else { throw CallBridgeError(code: "camera") }
        }
    }

    private func media(_ call: CallSession, camera: Bool) async throws {
        guard valid(call), call.accepted else { return }
        owner?.player.stop()
        try await call.audio.start(handle: call.handle)
        guard valid(call) else { call.audio.stop(); return }
        let sharingCamera = camera && owner?.hidden == false && UIApplication.shared.applicationState == .active
        call.speaker = sharingCamera
        call.audio.speaker(sharingCamera)
        if !call.group {
            do {
                try await call.video.start(handle: call.handle, camera: sharingCamera)
                guard valid(call) else { call.video.stop(); return }
                call.videoStarted = true
                call.camera = call.video.cameraOn
                CallBridge.tell(["op":"camera", "handle":call.handle, "on":call.camera])
            } catch {
                call.video.stop()
                guard valid(call) else { return }
                call.camera = false
                call.notice = "Video is unavailable. Audio stays connected."
                CallBridge.tell(["op":"camera", "handle":call.handle, "on":false])
            }
        }
    }

    private func watch(_ call: CallSession) {
        guard call.monitor == nil else { return }
        call.monitor = Task { [weak self, weak call] in
            guard let self, let call else { return }
            while !Task.isCancelled, valid(call) {
                if call.incoming, !call.accepted, (call.until ?? .distantPast) <= now() { terminate(call, "Missed call"); return }
                if !call.accepted, call.handle == 0 {
                    try? await Task.sleep(nanoseconds: 250_000_000)
                    continue
                }
                do {
                    let news = try await CallBridge.ask(["op":"news", "handle":call.handle, "wait_ms":500], waiting: true)
                    guard !Task.isCancelled, valid(call) else { return }
                    let event = news.number("event")
                    if call.videoStarted, call.camera != call.video.cameraOn {
                        call.camera = call.video.cameraOn
                        CallBridge.tell(["op":"camera", "handle":call.handle, "on":call.camera])
                    }
                    if call.videoStarted, let error = call.video.error { call.notice = error }
                    if event == 7 { call.remoteCamera = true }
                    if event == 8 { call.remoteCamera = false }
                    if event == 9 {
                        let reply = try await CallBridge.ask(["op":"people", "handle":call.handle])
                        guard valid(call) else { return }
                        updatePeople(call, rows: reply.rows("people"))
                    }
                    let phase = call.phase.receiving(event, incoming: call.incoming && !call.accepted)
                    if case .ended(let reason) = phase { terminate(call, reason); return }
                    call.phase = phase
                    if phase == .talking, call.connectedAt == nil { call.connectedAt = now() }
                } catch { if valid(call) { fail(call, error) }; return }
            }
        }
    }

    func mute(_ call: CallSession) {
        guard interactive(call), call.canControl else { return }
        call.muted.toggle()
        CallBridge.tell(["op":"mute", "handle":call.handle, "on":call.muted])
    }

    func speaker(_ call: CallSession) {
        guard interactive(call), call.canControl else { return }
        call.speaker.toggle(); call.audio.speaker(call.speaker)
    }

    func camera(_ call: CallSession) async {
        guard valid(call), call.canControl, !call.group, let owner, !owner.hidden else { return }
        call.cameraRevision &+= 1
        let revision = call.cameraRevision
        let on = !call.camera
        do {
            if on {
                guard await AVCaptureDevice.requestAccess(for: .video) else { throw CallBridgeError(code: "camera") }
                guard valid(call), revision == call.cameraRevision, !owner.hidden else { return }
            }
            try await call.video.camera(on)
            guard valid(call) else { call.video.stop(); return }
            guard revision == call.cameraRevision else { return }
            call.camera = call.video.cameraOn
            CallBridge.tell(["op":"camera", "handle":call.handle, "on":call.camera])
        } catch { if valid(call) { call.notice = "Allow camera access in Settings to share video." } }
    }

    private func updatePeople(_ call: CallSession, rows: [Row]) {
        var seen: Set<String> = [call.origin.account]
        call.participants = rows.compactMap { row in
            let id = row.text("id")
            guard CallInvitePolicy.identifier(id), seen.insert(id).inserted else { return nil }
            return CallSession.Person(id: id, name: call.members.first { $0.id == id }?.shown ?? "Messenger user",
                                      muted: row.flag("muted"), ringing: row.flag("ringing"))
        }
    }

    func refreshInvitees(_ call: CallSession) async {
        guard interactive(call), call.canInvite, let model = owner else { return }
        call.refreshingInvitees = true
        defer { call.refreshingInvitees = false }
        do {
            let fresh = Info(try await model.ask("info", in: call.spot.id))
            guard !Task.isCancelled, interactive(call), call.canControl else { return }
            guard fresh.plainGroup, !fresh.held, !fresh.blocked, !fresh.restricted else {
                call.members = []; call.notice = "This group is not available to ring."; return
            }
            let reply = try await CallBridge.ask(["op":"people", "handle":call.handle])
            guard !Task.isCancelled, interactive(call), call.canControl else { return }
            call.members = fresh.members
            updatePeople(call, rows: reply.rows("people"))
        } catch { if valid(call) { call.notice = "Couldn’t refresh group members. Try again." } }
    }

    /// Preparing or cancelling a confirmation has no signaling side effects.
    func prepareInvite(_ call: CallSession, people: [String]) -> CallInviteConfirmation? {
        guard interactive(call), call.canInvite,
              let people = CallInvitePolicy.recipients(people, eligible: call.candidates.map(\.id)) else { return nil }
        return CallInviteConfirmation(callID: call.id, origin: call.origin, people: people)
    }

    @discardableResult func invite(_ call: CallSession, confirmed request: CallInviteConfirmation) async -> Bool {
        guard interactive(call), call.canInvite, request.callID == call.id, request.origin == call.origin,
              !call.confirmations.contains(request.id),
              CallInvitePolicy.recipients(request.people, eligible: call.candidates.map(\.id)) == request.people,
              let model = owner else { return false }
        call.confirmations.insert(request.id)
        call.inviting = true
        defer { call.inviting = false }
        do {
            let fresh = Info(try await model.ask("info", in: call.spot.id))
            guard !Task.isCancelled, interactive(call), call.canControl, call.phase == .talking else { return false }
            guard fresh.plainGroup, !fresh.held, !fresh.blocked, !fresh.restricted else {
                call.members = []; call.notice = "This group is not available to ring."; return false
            }
            call.members = fresh.members
            let reply = try await CallBridge.ask(["op":"people", "handle":call.handle])
            guard !Task.isCancelled, interactive(call), call.canControl, call.phase == .talking else { return false }
            updatePeople(call, rows: reply.rows("people"))
            guard CallInvitePolicy.recipients(request.people, eligible: call.candidates.map(\.id)) == request.people else {
                call.notice = "The people available to ring changed. Choose again."
                return false
            }
            _ = try await CallBridge.ask(["op":"invite", "handle":call.handle, "people":request.people, "consent":true])
            guard valid(call) else { return false }
            call.invited.formUnion(request.people)
            return true
        } catch {
            if valid(call) { call.notice = "Couldn’t ring those people. Choose again to retry." }
            return false
        }
    }

    func moved() {
        expireOffers()
        if let call = current, valid(call), call.handle != 0 { CallBridge.tell(["op":"moved", "handle":call.handle]) }
    }

    /// The app moved into the background: retain an accepted audio call, stop sharing the camera.
    func backgrounded() {
        guard let call = current else { return }
        call.cameraRevision &+= 1
        let revision = call.cameraRevision
        if call.videoStarted || call.camera {
            call.camera = false
            CallBridge.tell(["op":"camera", "handle":call.handle, "on":false])
            Task { [weak self, weak call] in
                guard let self, let call, valid(call), call.cameraRevision == revision else { return }
                try? await call.video.camera(false)
            }
        }
    }

    func end(_ call: CallSession) {
        guard current === call, !call.phase.ended else { return }
        if call.incoming, !call.accepted { took(call, declined: true) }
        terminate(call, call.incoming && !call.accepted ? "Call declined" : "Call ended")
    }

    /// Sign-out, expiration, account switch and shutdown must call this before changing credentials.
    func stop() {
        resolving?.cancel(); resolving = nil; ringing = nil
        clearWaiting()
        if let call = current { terminate(call, "Call ended") }
        current = nil; presented = nil; owner = nil
    }

    func minimize(_ call: CallSession) {
        guard current === call, call.accepted, !call.phase.ended else { return }
        presented = nil
    }

    func restore(_ call: CallSession) {
        #if DEMO
        if let owner, owner.demo, !owner.hidden, current === call, call.handle == 0,
           call.accepted, !call.phase.ended { presented = call; return }
        #endif
        guard interactive(call), call.accepted else { return }
        presented = call
    }

    #if DEMO
    /// Simulator-only presentation fixture. No native handle, permissions or media.
    func demoPresentation(_ model: Model, chat: Chat) {
        guard model.demo, let account = model.account, current == nil else { return }
        let origin = CallOrigin(account: account, inbox: model.inbox, session: 0)
        let call = CallSession(origin: origin, spot: chat.spot, title: chat.name, group: false, video: false)
        call.accepted = true
        call.phase = .talking
        call.connectedAt = now()
        owner = model
        current = call
        presented = call
    }
    #endif

    /// Closing presentation can minimize a live call; only End call tears it down.
    func dismiss() {
        guard let call = current else { return }
        guard call.phase.ended else { minimize(call); return }
        current = nil; presented = nil
    }

    private func took(_ call: CallSession, declined: Bool) {
        guard !call.acknowledged, let token = call.token, let model = owner, Self.origin(model) == call.origin else { return }
        call.acknowledged = true
        // Freeze the origin. A late task can never acknowledge a ring on a newly signed-in session.
        let question: Row = ["op":"chat", "session":call.origin.session, "inbox":call.origin.inbox, "account":call.origin.account,
                             "thread":call.spot.id, "ask":["took_call":["token":token, "declined":declined]]]
        Task { _ = try? await Engine.ask(question) }
    }

    private func terminate(_ call: CallSession, _ reason: String) {
        guard !call.phase.ended else { return }
        call.monitor?.cancel(); call.monitor = nil
        call.listener?.cancel()
        // Drain the media callbacks before retiring their bridge handle.
        let handle = call.handle; call.handle = 0
        call.audio.stop(); call.video.stop()
        CallBridge.end(handle)
        call.videoStarted = false; call.cameraRevision &+= 1
        call.camera = false; call.remoteCamera = false; call.phase = .ended(reason)
        if current === call { clearWaiting(); owner?.callEnded() }
    }

    private func fail(_ call: CallSession, _ error: Error) {
        guard current === call, !call.phase.ended else { return }
        let code = (error as? CallBridgeError)?.code
        let reason: String
        switch code {
        case "microphone": reason = "Allow microphone access in Settings to make calls."
        case "camera": reason = "Allow camera access in Settings to make video calls."
        case "wrong_account": reason = "Account changed. Start the call again."
        case "busy": reason = "Another call is already active."
        default: reason = "This call couldn’t connect in Pigeon. You can try Messenger."
        }
        terminate(call, reason)
    }

    func external() async {
        if let call = current, !call.phase.ended {
            // Unsupported incoming paths never entered a call. Leave its offer for Messenger.
            if call.incoming && !call.accepted { terminate(call, "Continue in Messenger") }
            else { Toast.say("End this call before switching to Messenger."); return }
        }
        guard let url = URL(string: "fb-messenger://threads") else { return }
        if await !UIApplication.shared.open(url) { Toast.say("Messenger isn’t installed.") }
    }
}

extension Question {
    @MainActor static func call(model: Model, spot: Spot, info: Info, video: Bool, name: String) -> Question {
        guard !info.held, !info.blocked, !info.restricted,
              info.single || info.plainGroup && !video else { return .call(video: video, name: name) }
        let origin = Calls.origin(model)
        let words = info.plainGroup ? "Join or start an audio call in \(name)? Other members can join. You can choose who to ring once connected."
            : "Start a \(video ? "video" : "audio") call with \(name) in Pigeon? \(video ? "Your microphone and camera will turn on." : "Your microphone will turn on.")"
        return Question(title: video ? "Video call" : info.plainGroup ? "Group audio call" : "Audio call", text: words,
                        button: info.plainGroup ? "Join call" : "Call") {
            await model.calls.start(model: model, spot: spot, info: info, video: video, origin: origin)
        }
    }
}
