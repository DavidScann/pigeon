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
        AutoSaveDefaults.shared.values = [:]
        if enabled { Choice.chooseSavePhotos(true, at: 100) }
        UIApplication.shared.applicationState = .active; UIApplication.shared.isProtectedDataAvailable = true
        PHPhotoLibrary.status = .authorized; PHPhotoLibrary.authorizations = 0; PHPhotoLibrary.changes = 0
        PHPhotoLibrary.fail = false; PHPhotoLibrary.beforeAuthorization = nil; PHPhotoLibrary.beforeChanges = nil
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
    }
}
