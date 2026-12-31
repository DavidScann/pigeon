import Foundation

/// Runs the production choice, notification photo filter, Media guard and Saving.save with synthetic hosts.
@main enum AutoSaveTests {
    @MainActor private static var checks = 0
    @MainActor private static func check(_ yes: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1
        precondition(yes(), "AutoSaveTests.swift:\(line): \(why)")
    }
    private static func row(_ id: String = "photo", at: UInt64 = 100, fields: Row = [:]) -> Row {
        ["id": id, "thread": "chat", "sender": "200", "kind": "Image", "at": NSNumber(value: at)]
            .merging(fields) { _, new in new }
    }
    @MainActor private static func reset(enabled: Bool = true) -> Model {
        AutoSaveNotices.resetForHost()
        AutoSaveDefaults.shared.values = [:]
        if enabled { Choice.chooseSavePhotos(true, at: 100) }
        UIApplication.shared.applicationState = .active; UIApplication.shared.isProtectedDataAvailable = true
        PHPhotoLibrary.status = .authorized; PHPhotoLibrary.authorizations = 0; PHPhotoLibrary.changes = 0
        PHPhotoLibrary.fail = false; PHPhotoLibrary.beforeAuthorization = nil; PHPhotoLibrary.beforeChanges = nil; PHPhotoLibrary.afterChanges = nil
        AutoSaveLibrary.shared.reset(); FileType.type = "image/jpeg"; FileType.detected = "jpg"; Toast.messages = []
        return Model()
    }
    @MainActor private static func save(_ model: Model, _ rows: [Row]? = nil, valid: @escaping @MainActor () -> Bool = { true }) async {
        await AutoSaveNotices.savePhotos(rows ?? [row()], "100", model, valid: valid)
    }
    @MainActor static func main() async {
        choices()
        await filtering()
        await exports()
        await transitions()
        await eligibilityChanges()
        await retries()
        await dataSaver()
        await queuedTransitions()
        await persistence()
        print("PASS \(checks) automatic photo-save assertions")
    }

    @MainActor private static func choices() {
        _ = reset(enabled: false)
        check(!Choice.on(Choice.savePhotos) && Choice.photoSaveStart == nil, "saving defaults to off")
        Choice.chooseSavePhotos(true, at: 100)
        check(Choice.on(Choice.savePhotos) && Choice.photoSaveStart == 100, "enable records the start time")
        Choice.chooseSavePhotos(false, at: 100)
        check(Choice.photoSaveStart == nil, "off has no eligible start")
        Choice.chooseSavePhotos(true, at: 100)
        check(Choice.photoSaveStart == 101, "off/on in one millisecond still invalidates old saves")
        Choice.chooseSavePhotos(true, at: 90)
        check(Choice.photoSaveStart == 102, "clock rollback cannot reuse an old opt-in")
        for bad: Any in [true, -1, 1.5, Double.nan, Double.infinity, Double(Int64.max), UInt64.max, "100", NSNull()] {
            AutoSaveDefaults.shared.set(bad, forKey: Choice.savePhotosSince)
            check(Choice.photoSaveStart == nil, "invalid persisted timestamp fails closed: \(bad)")
        }
    }

    @MainActor private static func filtering() async {
        let wrong: [Row] = [
            row(at: 99), row(fields: ["sender": "100"]), row(fields: ["sender": ""]),
            row(fields: ["sender": NSNull()]), row(fields: ["id": ""]), row(fields: ["thread": ""]),
            row(fields: ["at": -1]), row(fields: ["at": true]), row(fields: ["at": 100.5]),
            row(fields: ["at": "100"]), row(fields: ["at": Double.nan]), row(fields: ["at": NSNull()]),
            row(fields: ["unsent": true]), row(fields: ["unsaved": true]), row(fields: ["event": true]),
            row(fields: ["expires_ms": 9_999_999_999_999]), row(fields: ["expires_ms": "unknown"]),
        ] + ["ViewOnce", "OncePhoto", "OnceVideo", "ReplayPhoto", "ReplayVideo", "ViewedPhoto", "ViewedVideo",
             "Camera", "Gif", "Video", "Voice", "Audio", "Document", "Sticker", "Other", "Text"].map { row(fields: ["kind": $0]) }
        for invalid in wrong {
            let model = reset()
            await save(model, [invalid])
            check(model.queries.isEmpty && model.media.loads == 0 && AutoSaveLibrary.shared.saved.isEmpty, "invalid photo never reaches eligibility, download or Photos: \(invalid)")
        }
        var model = reset()
        await save(model, [row(), row(), row("other-photo", at: 101, fields: ["muted": true, "expires_ms": NSNull()])])
        check(AutoSaveLibrary.shared.saved.count == 2, "exact boundary is allowed, duplicate rows save once and notification mutes do not suppress photo eligibility")
        check(model.queries.allSatisfy { $0.thread == "chat" && $0.fields["since_ms"] as? UInt64 == 100 }, "the original enable time and conversation reach every Rust check")
        check(model.queries.count == 6 && PHPhotoLibrary.authorizations == 2, "eligibility is re-read before loading, authorization and committing each photo")
        model = reset(enabled: false)
        AutoSaveDefaults.shared.set(true, forKey: Choice.savePhotos)
        await save(model, [row(at: 1_000_000)])
        check(Choice.photoSaveStart != nil && model.queries.isEmpty && model.media.loads == 0, "legacy Boolean setting gets a start time without saving existing history")
    }

    @MainActor private static func exports() async {
        for mime in ["image/jpeg", "image/png", "image/webp"] {
            let model = reset(); FileType.type = mime
            await save(model)
            check(AutoSaveLibrary.shared.saved.count == 1 && Toast.messages.isEmpty, "a permitted \(mime) saves quietly")
        }
        for mime in ["image/gif", "image/heic", "video/mp4", "application/octet-stream", ""] {
            let model = reset(); FileType.type = mime
            await save(model)
            check(AutoSaveLibrary.shared.saved.isEmpty && PHPhotoLibrary.authorizations == 0, "a mislabeled or unsupported \(mime) never requests Photos access")
        }
        for ending: String? in [nil, "gif", "mp4", "heic"] {
            let model = reset(); FileType.detected = ending
            await save(model)
            check(AutoSaveLibrary.shared.saved.isEmpty && PHPhotoLibrary.authorizations == 0, "a JPEG filename cannot disguise non-still bytes")
        }
        for status: PHAuthorizationStatus in [.denied, .restricted, .notDetermined] {
            let model = reset(); PHPhotoLibrary.status = status
            await save(model)
            check(AutoSaveLibrary.shared.saved.isEmpty && PHPhotoLibrary.changes == 0 && Toast.messages.isEmpty, "denied Photos permission stays quiet")
        }
        var model = reset(); PHPhotoLibrary.status = .limited
        await save(model)
        check(AutoSaveLibrary.shared.saved.count == 1, "limited add permission is accepted")
        model = reset(); model.media.loaded = nil
        await save(model)
        check(AutoSaveLibrary.shared.saved.isEmpty && PHPhotoLibrary.authorizations == 0, "a failed load never requests Photos access")
        model = reset(); PHPhotoLibrary.fail = true
        await save(model)
        check(AutoSaveLibrary.shared.saved.isEmpty && Toast.messages.isEmpty, "Photos failure is quiet")
        model = reset(enabled: false); FileType.type = "video/mp4"
        await Saving.save(Message(row(), me: "100"), model.media)
        check(AutoSaveLibrary.shared.saved.count == 1 && model.queries.isEmpty && Toast.messages == ["Saved"], "manual video saving retains its behavior without the auto-save guard")
        model = reset(); UIApplication.shared.applicationState = .background
        await save(model)
        check(AutoSaveLibrary.shared.saved.count == 1, "an unlocked device in background without app lock can save")
    }

    @MainActor private static func transitions() async {
        let transitions: [(String, (Model) -> Void)] = [
            ("off", { _ in Choice.chooseSavePhotos(false) }),
            ("off/on", { _ in Choice.chooseSavePhotos(false); Choice.chooseSavePhotos(true, at: 100) }),
            ("other account", { $0.account = "300" }),
            ("account round trip", { $0.accountGeneration += 1 }),
            ("account transition", { $0.accountBusy = true }),
            ("signed out", { $0.account = nil }),
            ("locked", { $0.hidden = true }),
            ("device protected", { _ in UIApplication.shared.isProtectedDataAvailable = false }),
            ("background lock", { _ in AutoSaveDefaults.shared.set(true, forKey: Choice.lock); UIApplication.shared.applicationState = .background }),
            ("demo account", { $0.demo = true }),
            ("replaced media", { $0.media = Media(); $0.media.model = $0 }),
        ]
        for stage in ["before", "query1", "file", "query2", "authorization", "query3", "commit"] {
            for (name, invalidate) in transitions {
                let model = reset(), original = model.media
                let generation = model.accountGeneration
                if stage == "before" { invalidate(model) }
                original.beforeLoad = { if stage == "file" { invalidate(model) } }
                model.beforeAsk = { count in if stage == "query\(count)" { invalidate(model) } }
                PHPhotoLibrary.beforeAuthorization = { if stage == "authorization" { invalidate(model) } }
                PHPhotoLibrary.beforeChanges = { if stage == "commit" { invalidate(model) } }
                await save(model, valid: { model.accountGeneration == generation && model.media === original })
                check(AutoSaveLibrary.shared.saved.isEmpty, "\(name) at \(stage) prevents automatic export")
                check(Toast.messages.isEmpty, "canceling automatic export stays quiet")
            }
        }
        let model = reset()
        var valid = true
        PHPhotoLibrary.beforeAuthorization = { valid = false }
        await save(model, valid: { valid })
        check(AutoSaveLibrary.shared.saved.isEmpty, "caller lifetime is checked after authorization")
        let canceled = reset()
        canceled.media.beforeLoad = { withUnsafeCurrentTask { $0?.cancel() } }
        await Task { await save(canceled) }.value
        check(AutoSaveLibrary.shared.saved.isEmpty && PHPhotoLibrary.authorizations == 0, "canceled work cannot save after loading")
    }

    @MainActor private static func eligibilityChanges() async {
        for stage in [1, 2, 3] {
            let model = reset()
            model.beforeAsk = { count in if count == stage { model.eligible = false } }
            await save(model)
            check(AutoSaveLibrary.shared.saved.isEmpty, "expiry, unsend or held chat rechecked at query \(stage) prevents export")
            if stage == 1 { check(model.media.loads == 0 && PHPhotoLibrary.authorizations == 0, "initially ineligible photos are never loaded") }
            if stage == 2 { check(PHPhotoLibrary.authorizations == 0, "a timer changed while loading does not prompt for Photos access") }
        }
        let model = reset(); model.readFails = true
        await save(model)
        check(model.media.loads == 0 && AutoSaveLibrary.shared.saved.isEmpty, "unavailable database fails closed")
        check(model.keep.saved.photoSaves?.pending.count == 1, "an unavailable policy read retains a retryable ID")
        model.readFails = false; model.eligible = false
        await save(model, [])
        check(model.keep.saved.photoSaves?.pending.isEmpty == true && model.media.loads == 0, "a definite per-message refusal discards pending work without downloading")
        model.eligible = true; await AutoSaveNotices.resumePhotoSaves(model)
        check(AutoSaveLibrary.shared.saved.isEmpty, "relaxing a message restriction cannot backfill a previously refused queued photo")
    }

    @MainActor private static func retries() async {
        for failure in ["file", "database", "Photos", "authorization"] {
            let model = reset()
            switch failure {
            case "file": model.media.loaded = nil
            case "database": model.readFails = true
            case "Photos": PHPhotoLibrary.fail = true
            default: PHPhotoLibrary.status = .denied
            }
            await save(model)
            check(model.keep.saved.photoSaves?.pending.map(\.id) == ["photo"], "\(failure) failure retains the original ID")
            check(model.keep.saved.photoSaves?.recent.isEmpty == true, "\(failure) failure is not reported as a success")
            model.media.loaded = URL(fileURLWithPath: "/synthetic/received-photo.jpg"); model.readFails = false
            PHPhotoLibrary.fail = false; PHPhotoLibrary.status = .authorized
            await save(model, [])
            check(AutoSaveLibrary.shared.saved.count == 1 && model.keep.saved.photoSaves?.pending.isEmpty == true, "\(failure) retries from an empty later snapshot")
            check(model.keep.saved.photoSaves?.recent.map(\.id) == ["photo"], "\(failure) success is remembered separately")
            let loads = model.media.loads
            await save(model, [row(), row()])
            await AutoSaveNotices.resumePhotoSaves(model)
            check(AutoSaveLibrary.shared.saved.count == 1 && model.media.loads == loads, "successful photos never download or save again on repeated snapshots")
            check(model.media.automaticLoads.allSatisfy { $0 }, "automatic exports mark Media.file as automatic")
        }

        var model = reset()
        model.media.beforeLoad = {
            check(model.keep.writes.count == 1, "candidates are persisted before the download suspends")
            let written = try! JSONDecoder().decode(Keep.Saved.self, from: model.keep.writes[0])
            check(written.photoSaves?.pending.map(\.id) == ["photo"], "the pre-download write includes the pending ID")
            await save(model, [row(), row("arrived-during-save", at: 101)])
            await AutoSaveNotices.resumePhotoSaves(model)
        }
        await save(model)
        check(AutoSaveLibrary.shared.saved.count == 1 && model.media.loads == 1, "overlapping drain requests export a given photo only once")
        check(model.keep.saved.photoSaves?.pending.map(\.id) == ["arrived-during-save"], "success does not overwrite work queued by a reentrant refresh")
        model.media.beforeLoad = nil
        await save(model, [])
        check(AutoSaveLibrary.shared.saved.count == 2, "work queued during a drain is picked up by the next sync")

        model = reset(enabled: false)
        await Saving.save(Message(row(), me: "100"), model.media)
        check(model.media.automaticLoads == [false], "manual export remains independent of automatic transfer policy")

        model = reset()
        PHPhotoLibrary.afterChanges = { model.hidden = true; AutoSaveNotices.photoPrivacyChanged(model) }
        await save(model)
        check(model.keep.saved.photoSaves?.recent.map(\.id) == ["photo"], "a real success is retained if privacy changes while PhotoKit completes")
        model = reset()
        PHPhotoLibrary.afterChanges = { model.media = Media(); model.media.model = model }
        await save(model)
        check(model.keep.saved.photoSaves?.recent.map(\.id) == ["photo"], "a real success remains deduplicated if the media cache is replaced after commit")

        model = reset()
        PHPhotoLibrary.beforeChanges = { model.sparing = true }
        await save(model)
        check(PHPhotoLibrary.changes == 1 && AutoSaveLibrary.shared.saved.isEmpty, "an accepted empty PhotoKit block creates no asset")
        check(model.keep.saved.photoSaves?.recent.isEmpty == true && model.keep.saved.photoSaves?.pending.count == 1, "an empty PhotoKit block stays retryable")
    }

    @MainActor private static func dataSaver() async {
        for stage in ["before", "query1", "file", "query2", "authorization", "query3", "commit"] {
            let model = reset()
            if stage == "before" { model.sparing = true }
            model.beforeAsk = { count in if stage == "query\(count)" { model.sparing = true } }
            model.media.beforeLoad = { if stage == "file" { model.sparing = true } }
            PHPhotoLibrary.beforeAuthorization = { if stage == "authorization" { model.sparing = true } }
            PHPhotoLibrary.beforeChanges = { if stage == "commit" { model.sparing = true } }
            await save(model)
            check(AutoSaveLibrary.shared.saved.isEmpty, "data saver at \(stage) defers automatic handover")
            check(model.keep.saved.photoSaves?.pending.map(\.id) == ["photo"] && model.keep.saved.photoSaves?.recent.isEmpty == true, "data saver at \(stage) preserves retry state")
            if stage == "before" { check(model.media.loads == 0 && model.queries.isEmpty && PHPhotoLibrary.authorizations == 0, "restricted data performs no download, eligibility read or Photos prompt") }
            model.sparing = false; model.beforeAsk = nil; model.media.beforeLoad = nil
            PHPhotoLibrary.beforeAuthorization = nil; PHPhotoLibrary.beforeChanges = nil
            await AutoSaveNotices.resumePhotoSaves(model)
            check(AutoSaveLibrary.shared.saved.count == 1 && model.keep.saved.photoSaves?.pending.isEmpty == true, "unrestricted-data hook wakes \(stage) without new incoming rows")
        }
    }

    @MainActor private static func queuedTransitions() async {
        for transition in ["off", "off/on", "lock", "device lock", "background lock", "account", "account round trip"] {
            let model = reset()
            model.sparing = true
            await save(model)
            let previous = model.keep.saved.photoSaves!
            check(previous.pending.count == 1, "\(transition) starts with deferred work")
            switch transition {
            case "off", "off/on":
                Choice.chooseSavePhotos(false); AutoSaveNotices.photoPrivacyChanged(model)
                if transition == "off/on" { Choice.chooseSavePhotos(true); AutoSaveNotices.photoPrivacyChanged(model) }
            case "lock":
                model.hidden = true; AutoSaveNotices.photoPrivacyChanged(model)
                model.hidden = false; AutoSaveNotices.photoPrivacyChanged(model)
            case "device lock":
                UIApplication.shared.isProtectedDataAvailable = false; AutoSaveNotices.photoPrivacyChanged(model)
                UIApplication.shared.isProtectedDataAvailable = true; AutoSaveNotices.photoPrivacyChanged(model)
            case "background lock":
                AutoSaveDefaults.shared.set(true, forKey: Choice.lock); UIApplication.shared.applicationState = .background
                AutoSaveNotices.photoPrivacyChanged(model); UIApplication.shared.applicationState = .active
                AutoSaveNotices.photoPrivacyChanged(model)
            default:
                AutoSaveNotices.photosAccountChanged(model)
                model.accountGeneration += 1
                if transition == "account" { model.account = "300"; model.keep = Keep(); model.keep.saved.photoSaves = previous }
            }
            model.sparing = false
            await AutoSaveNotices.resumePhotoSaves(model)
            check(model.keep.saved.photoSaves?.pending.isEmpty == true && AutoSaveLibrary.shared.saved.isEmpty, "\(transition) cannot carry old pending work into a later drain")
            if transition != "off" {
                let boundary = model.keep.saved.photoSaves!.after
                await AutoSaveNotices.savePhotos([row(at: 100), row("new-after-transition", at: boundary + 1)], model.account!, model, valid: { true })
                check(model.keep.saved.photoSaves?.recent.map(\.id) == ["new-after-transition"], "\(transition) rejects repeated older snapshots but allows new arrivals")
            }
        }

        let model = reset()
        model.sparing = true; await save(model)
        let oldKeep = model.keep
        AutoSaveNotices.photosAccountChanged(model)
        model.account = "300"; model.accountGeneration += 1; model.keep = Keep()
        await AutoSaveNotices.resumePhotoSaves(model)
        AutoSaveNotices.photosAccountChanged(model)
        model.account = "100"; model.accountGeneration += 1; model.keep = oldKeep; model.sparing = false
        await save(model, [row()])
        check(AutoSaveLibrary.shared.saved.isEmpty && oldKeep.saved.photoSaves?.pending.isEmpty == true, "returning to the original account never resumes its old pending queue")
    }

    @MainActor private static func persistence() async {
        let legacy = try! JSONDecoder().decode(Keep.Saved.self, from: Data("{\"noticeRow\":12}".utf8))
        check(legacy.noticeRow == 12 && legacy.photoSaves == nil, "the real Saved schema decodes pre-queue settings")
        var queue = AutoSave.Queue(account: "100", since: 100)
        queue.append((0..<(AutoSave.maxPending + 10)).map { row("photo-\($0)") })
        check(queue.pending.count == AutoSave.maxPending && queue.pending.first?.id == "photo-10", "pending identifiers are bounded and retain the newest candidates")
        for index in 0..<(AutoSave.maxRecent + 10) {
            queue.finish(AutoSave.Photo(id: "done-\(index)", thread: "chat", at: 100), .saved)
        }
        check(queue.recent.count == AutoSave.maxRecent && queue.recent.first?.id == "done-10", "successful identifiers have a separate bounded window")
        var saved = legacy; saved.photoSaves = queue
        let encoded = try! JSONEncoder().encode(saved)
        check(try! JSONDecoder().decode(Keep.Saved.self, from: encoded) == saved, "both bounded lists survive the actual settings Codable round trip")
        check(queue.scoped(account: "300", since: 100).pending.isEmpty && queue.scoped(account: "300", since: 100).recent.isEmpty, "a persisted queue cannot be adopted by another account")
        let reenabling = queue.scoped(account: "100", since: 101)
        check(reenabling.pending.isEmpty && reenabling.recent == queue.recent, "a new opt-in drops pending IDs while retaining successful duplicate prevention")
        queue.discard(before: 1_000)
        check(queue.scoped(account: "100", since: 101).after == 1_000, "a clock rollback cannot move a privacy cutoff backwards on re-enable")

        let model = reset(); model.media.loaded = nil
        await save(model, [row(fields: ["body": "private-caption-must-not-persist", "url": "private-url-must-not-persist"])])
        let pending = model.keep.writes.last!
        let text = String(decoding: pending, as: UTF8.self)
        check(!text.contains("private-caption") && !text.contains("private-url"), "retry persistence contains IDs and timestamps without private message content")
        AutoSaveNotices.resetForHost()
        let reopened = Model(); reopened.keep.saved = try! JSONDecoder().decode(Keep.Saved.self, from: pending)
        await AutoSaveNotices.resumePhotoSaves(reopened)
        check(reopened.media.loads == 1 && AutoSaveLibrary.shared.saved.count == 1, "a same-account restart can retry a persisted ID without replaying incoming history")
        check(reopened.queries.allSatisfy { $0.fields["since_ms"] as? UInt64 == 100 }, "restart retry retains the original consent boundary")
        let successful = reopened.keep.writes.last!
        AutoSaveNotices.resetForHost()
        let anotherRestart = Model(); anotherRestart.keep.saved = try! JSONDecoder().decode(Keep.Saved.self, from: successful)
        await save(anotherRestart, [row()])
        check(anotherRestart.media.loads == 0 && AutoSaveLibrary.shared.saved.count == 1, "a successful ID remains deduplicated after another process restart")
    }
}
