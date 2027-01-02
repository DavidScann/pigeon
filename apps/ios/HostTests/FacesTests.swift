import Foundation

@main @MainActor enum FacesTests {
    static var root = URL(fileURLWithPath: "/")

    static func settle(_ milliseconds: UInt64 = 180) async throws {
        try await Task.sleep(nanoseconds: milliseconds * 1_000_000)
    }

    static func until(_ name: String, _ condition: () -> Bool) async throws {
        for _ in 0..<400 {
            if condition() { return }
            try await settle(5)
        }
        fatalError("Timed out: \(name)")
    }

    static func fixture(_ name: String, memoryLimit: Int = 64) throws -> (Faces, Model, FaceClock, URL) {
        Pictures.before = nil
        let folder = root.appendingPathComponent(name, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let clock = FaceClock(), model = Model(), faces = Faces(memoryLimit: memoryLimit, now: { clock.date })
        faces.model = model
        faces.open(folder)
        return (faces, model, clock, folder)
    }

    @discardableResult static func saved(_ folder: URL, key: String, version: String, value: String, at: Date) throws -> URL {
        let directory = folder.appendingPathComponent("faces", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent(key.replacingOccurrences(of: ":", with: "_") + "." + version)
        try Data(value.utf8).write(to: file)
        try FileManager.default.setAttributes([.modificationDate: at], ofItemAtPath: file.path)
        return file
    }

    static func files(_ folder: URL) -> [String] {
        try! FileManager.default.contentsOfDirectory(atPath: folder.appendingPathComponent("faces").path)
    }

    static func main() async throws {
        root = URL(fileURLWithPath: CommandLine.arguments[1])
        try await offlineAndSaver()
        try await throttlingAndVersions()
        try await queuedFailure()
        try await cacheRepair()
        try await boundedVisibleWork()
        try await targetedPublications()
        try await decodedRetention()
        try await scrollingRetention()
        try await lateAnswers()
        try await lateDecodesAndReopen()
        try await changedVersionDuringDownload()
        try await keyValidation()
        try await closingDuringInstall()
        precondition(!Pictures.edges.isEmpty && Pictures.edges.allSatisfy { $0 == 240 })
        precondition(Faces.initials(" \n\t " ).isEmpty)
        precondition(Faces.initials("\nAda\tLovelace  Byron") == "AL")
        precondition(Faces.initials("👨‍👩‍👧‍👦 Member") == "👨‍👩‍👧‍👦M")
        print("Faces passed offline recovery, Data saver, retry throttles, bounded work, stale/corrupt cache repair, lifecycle cancellation, version races and private key routing")
    }

    static func targetedPublications() async throws {
        let (faces, model, _, _) = try fixture("targeted")
        let pictures = (1...128).map { faces.picture(String($0)) }
        for number in 1...128 {
            let key = String(number)
            model.versions[key] = "1"; faces.want(key)
        }
        try await until("visible portraits decoded") { faces.images.count == 128 }
        precondition(pictures.allSatisfy { $0.image != nil && $0.$image.count == 1 })
        precondition(pictures[0] === faces.picture("1"))
        model.versions["1"] = "2"
        faces.changed()
        try await until("one portrait refreshed") { pictures[0].image?.value == "1-2" }
        precondition(pictures[0].$image.count == 2)
        precondition(pictures.dropFirst().allSatisfy { $0.$image.count == 1 })
        precondition(model.portraits.count == 129)
        faces.close()
        precondition(pictures.allSatisfy { $0.image == nil })
        precondition(pictures[0].$image.count == 3 && pictures.dropFirst().allSatisfy { $0.$image.count == 2 })
        print("Faces: refreshing one of 128 observed portraits publishes exactly once; 127 unrelated portraits stay unchanged")
    }

    static func decodedRetention() async throws {
        let (faces, model, clock, folder) = try fixture("decoded-retention", memoryLimit: 3)
        model.sparing = true
        for number in 1...5 {
            try saved(folder, key: String(number), version: "1", value: "image:cached-\(number)", at: clock.date)
        }
        faces.open(folder)
        let first = faces.picture("1"), second = faces.picture("2")
        for key in ["1", "2", "3"] {
            faces.want(key)
            try await until("retained \(key)") { faces.images[key] != nil }
            faces.unwant(key)
        }
        weak var oldSecond = second.image
        faces.want("1"); faces.want("1"); faces.unwant("1")
        faces.want("4")
        try await until("least recently used picture evicted") { faces.images["4"] != nil }
        precondition(faces.images.count == 3 && Set(faces.images.keys) == ["1", "3", "4"])
        precondition(second.image == nil && oldSecond == nil && first.image?.value == "cached-1")
        faces.want("2")
        try await until("evicted picture reread from disk") { second.image?.value == "cached-2" }
        precondition(faces.images.count == 3 && faces.images["3"] == nil && model.portraits.isEmpty)
        // More visible portraits than the budget must all remain until their final view leaves.
        faces.want("3"); faces.want("5")
        try await until("all visible portraits pinned") { faces.images.count == 5 }
        precondition(first.image?.value == "cached-1")
        faces.unwant("1")
        precondition(first.image == nil && faces.images.count == 4)
        faces.unwant("2")
        precondition(second.image == nil && faces.images.count == 3)
        for key in ["3", "4", "5"] { faces.unwant(key) }
        faces.close()
        // Live row observations must also receive the new account's picture after reset.
        let next = folder.appendingPathComponent("next")
        try saved(next, key: "1", version: "1", value: "image:new-account", at: clock.date)
        model.accountGeneration += 1
        faces.open(next); faces.want("1")
        try await until("observation survives account reset") { first.image?.value == "new-account" }
        faces.close()
    }

    static func scrollingRetention() async throws {
        let (faces, model, clock, folder) = try fixture("scrolling", memoryLimit: 8)
        model.sparing = true
        for number in 1...200 {
            try saved(folder, key: String(number), version: "1", value: "image:scroll-\(number)", at: clock.date)
        }
        faces.open(folder)
        let pinned = faces.picture("1")
        faces.want("1")
        try await until("pinned scrolling portrait") { pinned.image != nil }
        var peak = 0
        // Retain recycled row objects too, as SwiftUI can keep them alive beyond disappearance.
        var rows: [Faces.Picture] = []
        for number in 2...200 {
            let key = String(number), picture = faces.picture(String(number))
            rows.append(picture)
            faces.want(key)
            try await until("scrolling portrait \(number)") { picture.image != nil }
            faces.unwant(key)
            peak = max(peak, faces.images.count)
            precondition(faces.images.count <= 8 && pinned.image != nil)
            precondition(rows.filter { $0.image != nil }.count <= 7)
        }
        precondition(peak == 8 && files(folder).count == 200 && model.portraits.isEmpty)
        faces.close()
        precondition(pinned.image == nil && rows.allSatisfy { $0.image == nil })
        print("Faces: scrolled 200 disk portraits with 200 live row objects; peak decoded retention 8 at budget 8; visible portrait stayed pinned")
    }

    static func closingDuringInstall() async throws {
        for boundary in ["close", "account", "session", "saver", "unwanted"] {
            let (faces, model, _, folder) = try fixture("install-" + boundary)
            model.versions["1"] = "1"
            let finished = FaceGate()
            model.beforeVersions = { _ in
                if model.questions.count == 2 {
                    // Queue the boundary while the final confirmation is returning. Installing
                    // the cache entry now suspends for off-thread file metadata preparation.
                    Task { @MainActor in
                        switch boundary {
                        case "close": faces.close(); faces.open(folder.appendingPathComponent("next"))
                        case "account": model.accountGeneration += 1
                        case "session": model.session = 2
                        case "saver": model.sparing = true; faces.changed()
                        default: faces.unwant("1")
                        }
                        await finished.hold()
                    }
                }
            }
            faces.want("1")
            try await until("install boundary \(boundary)") { finished.arrivals == 1 }
            finished.release()
            try await until("cancelled install cleaned up") { files(folder).isEmpty }
            precondition(faces.images.isEmpty)
            faces.close()
        }
    }

    static func offlineAndSaver() async throws {
        let (faces, model, clock, folder) = try fixture("offline")
        model.session = nil; model.online = false; model.sparing = true
        try saved(folder, key: "c:1", version: "1", value: "image:offline", at: clock.date)
        faces.open(folder)
        faces.want("c:1")
        try await until("saved offline avatar") { faces.images["c:1"]?.value == "offline" }
        try await settle()
        precondition(model.questions.isEmpty && model.portraits.isEmpty)
        model.session = 2; model.online = true; model.versions["c:1"] = "2"
        faces.changed()
        try await settle()
        precondition(model.questions.isEmpty && model.portraits.isEmpty)
        model.sparing = false
        faces.changed()
        try await until("resume after Data saver") { faces.images["c:1"]?.value == "c:1-2" }
        precondition(model.portraits == ["c:1"] && !files(folder).contains("c_1.1"))
        faces.close()

        let (missing, booting, _, _) = try fixture("initial-miss")
        booting.online = false
        missing.want("15")
        try await settle()
        precondition(booting.questions == [["15"]] && booting.portraits.isEmpty)
        booting.online = true; booting.versions["15"] = "9"
        missing.changed()
        try await until("initial version miss recovers at live") { missing.images["15"] != nil }
        precondition(booting.portraits == ["15"])
        missing.close()
    }

    static func throttlingAndVersions() async throws {
        let (faces, model, clock, _) = try fixture("retry")
        model.versions["1"] = "23"; model.failures["1"] = 1
        faces.want("1")
        try await until("first failed download") { model.portraits.count == 1 && model.active == 0 }
        // Binding another row rechecks versions without overriding this key's backoff.
        faces.want("2")
        try await settle()
        precondition(model.portraits.count == 1)
        clock.date.addTimeInterval(61)
        faces.want("3")
        try await until("retry after throttle") { faces.images["1"] != nil }
        precondition(model.portraits == ["1", "1"])
        model.versions["1"] = "24"; model.failures["1"] = 1
        faces.changed()
        try await until("changed avatar fails") { model.portraits.count == 3 && model.active == 0 }
        precondition(faces.images["1"]?.value == "1-23")
        model.session = 3
        faces.changed()
        try await until("reconnect clears failure throttle") { faces.images["1"]?.value == "1-24" }
        precondition(model.portraits.count == 4)
        model.versions["1"] = "25"; model.failures["1"] = 1
        faces.changed()
        try await until("clock retry first failure") { model.portraits.count == 5 && model.active == 0 }
        clock.date.addTimeInterval(-120)
        faces.want("4")
        try await until("clock rollback does not lock out retry") { faces.images["1"]?.value == "1-25" }
        faces.close()
    }

    static func cacheRepair() async throws {
        let (faces, model, clock, folder) = try fixture("cache")
        let old = try saved(folder, key: "1", version: "1", value: "image:old", at: clock.date.addingTimeInterval(-86_401))
        try saved(folder, key: "1", version: "2", value: "image:recent", at: clock.date)
        try saved(folder, key: "2", version: "5", value: "corrupt", at: clock.date)
        try saved(folder, key: "3", version: "6", value: "image:stale", at: clock.date.addingTimeInterval(-86_400))
        try saved(folder, key: "4", version: "7", value: "image:future", at: clock.date.addingTimeInterval(60))
        try saved(folder, key: "5", version: "8", value: "image:unknown", at: clock.date)
        faces.open(folder)
        model.versions = ["1": "2", "2": "5", "3": "6", "4": "7"]
        let gate = FaceGate()
        model.beforePicture = { _, _ in await gate.hold() }
        for key in ["1", "2", "3", "4", "5"] { faces.want(key) }
        try await until("stale requests start") { gate.arrivals == 3 }
        precondition(faces.images["1"]?.value == "recent" && !model.portraits.contains("1"))
        precondition(faces.images["2"] == nil && faces.images["3"]?.value == "stale" && faces.images["4"]?.value == "future")
        precondition(faces.images["5"]?.value == "unknown")
        gate.release()
        try await until("repaired corrupt and stale files") { faces.images["2"]?.value == "2-5" && faces.images["3"]?.value == "3-6" && faces.images["4"]?.value == "4-7" }
        precondition(Set(model.portraits) == ["2", "3", "4"])
        precondition(FileManager.default.fileExists(atPath: old.path))
        faces.changed()
        try await settle()
        precondition(model.portraits.count == 3 && faces.images["5"]?.value == "unknown")
        precondition(files(folder).allSatisfy { !$0.hasSuffix(".download") })
        faces.close()
    }

    static func queuedFailure() async throws {
        let (faces, model, clock, _) = try fixture("queued-failure")
        model.versions["1"] = "1"; model.failures["1"] = 1
        let gate = FaceGate()
        model.beforePicture = { _, _ in await gate.hold() }
        faces.want("1")
        try await until("first queued failure starts") { gate.arrivals == 1 }
        faces.want("2")
        try await until("new row checks loading portrait") { model.questions.count == 2 }
        gate.release()
        try await until("failed request completes") { model.active == 0 }
        try await settle(20)
        precondition(model.portraits.count == 1 && faces.images.isEmpty)
        clock.date.addTimeInterval(61)
        faces.want("3")
        try await until("queued failure retries after cooldown") { faces.images["1"] != nil }
        precondition(model.portraits.count == 2)
        faces.close()
    }

    static func boundedVisibleWork() async throws {
        let (faces, model, _, _) = try fixture("batch")
        let gate = FaceGate()
        model.beforePicture = { _, _ in await gate.hold() }
        for number in 1...140 { let key = String(number); model.versions[key] = "1"; faces.want(key) }
        // A shared portrait remains wanted until its final view leaves.
        faces.want("1"); faces.unwant("1")
        try await until("bounded download queue") { model.questions.count == 3 && gate.arrivals == 4 }
        precondition(model.questions.allSatisfy { $0.count <= 64 } && model.maximumActive == 4)
        precondition(model.questions.flatMap { $0 }.count == 140)
        for number in 2...140 { faces.unwant(String(number)) }
        gate.release()
        try await until("shared portrait remains") { faces.images["1"] != nil && model.active == 0 }
        precondition(faces.images.count == 1 && model.portraits.count == 4)
        faces.want("c:999"); faces.unwant("c:999")
        faces.changed()
        try await settle()
        precondition(model.questions.last == ["1"])
        faces.unwant("1")
        let count = model.questions.count
        faces.changed()
        try await settle()
        precondition(model.questions.count == count)
        faces.close()
    }

    static func lateAnswers() async throws {
        let (faces, model, clock, folder) = try fixture("late-disk")
        try saved(folder, key: "1", version: "1", value: "image:old-account", at: clock.date)
        faces.open(folder)
        let gate = FaceGate()
        Pictures.before = { _ in await gate.hold() }
        faces.want("1")
        try await until("old disk read suspended") { gate.arrivals == 1 }
        faces.close(); model.accountGeneration += 1
        Pictures.before = nil
        let later = folder.appendingPathComponent("later")
        faces.open(later)
        gate.release()
        try await settle(20)
        precondition(faces.images.isEmpty && model.portraits.isEmpty)
        faces.close()

        for boundary in ["close", "account", "session", "saver", "unwanted"] {
            let (faces, model, _, folder) = try fixture("late-download-" + boundary)
            model.versions["1"] = "1"
            let gate = FaceGate()
            model.beforePicture = { _, _ in await gate.hold() }
            faces.want("1")
            try await until("download waits for \(boundary)") { gate.arrivals == 1 }
            switch boundary {
            case "close": faces.close(); faces.open(folder.appendingPathComponent("next"))
            case "account": model.accountGeneration += 1
            case "session": model.session = 2
            case "saver": model.sparing = true; faces.changed()
            default: faces.unwant("1")
            }
            gate.release()
            try await until("discard late \(boundary) response") { model.active == 0 }
            try await settle(20)
            precondition(faces.images.isEmpty && files(folder).isEmpty)
            faces.close()
        }

        let (waiting, bridge, _, _) = try fixture("late-version")
        bridge.versions["1"] = "1"
        let versions = FaceGate()
        bridge.beforeVersions = { _ in await versions.hold() }
        waiting.want("1")
        try await until("version request suspended") { versions.arrivals == 1 }
        bridge.session = 2
        versions.release()
        try await settle(20)
        precondition(bridge.portraits.isEmpty && waiting.images.isEmpty)
        waiting.close()
    }

    static func changedVersionDuringDownload() async throws {
        let (faces, model, _, folder) = try fixture("changed-version")
        model.versions["1"] = "1"
        let gate = FaceGate()
        model.beforePicture = { _, _ in if model.portraits.count == 1 { await gate.hold() } }
        faces.want("1")
        try await until("old version download suspended") { gate.arrivals == 1 }
        model.versions["1"] = "2"
        gate.release()
        try await until("downloaded bytes match checked version") { faces.images["1"]?.value == "1-2" }
        precondition(model.portraits == ["1", "1"] && files(folder) == ["1.2"])
        faces.close()
    }

    static func lateDecodesAndReopen() async throws {
        for stage in ["decode", "confirmation"] {
            let (faces, model, _, folder) = try fixture("late-" + stage)
            model.versions["1"] = "1"
            let gate = FaceGate()
            if stage == "decode" { Pictures.before = { _ in await gate.hold() } }
            else { model.beforeVersions = { _ in if model.questions.count == 2 { await gate.hold() } } }
            faces.want("1")
            try await until("late \(stage) suspended") { gate.arrivals == 1 }
            model.accountGeneration += 1
            gate.release()
            try await until("late \(stage) cleaned up") { files(folder).isEmpty }
            precondition(faces.images.isEmpty)
            faces.close()
        }
        let (faces, model, _, folder) = try fixture("reopen-same-account")
        model.versions["1"] = "1"
        let gate = FaceGate()
        model.beforePicture = { _, _ in await gate.hold() }
        faces.want("1")
        try await until("old account request suspended") { gate.arrivals == 1 }
        faces.close(); faces.open(folder)
        model.versions["1"] = "2"; model.beforePicture = nil
        faces.want("1")
        try await until("same account reopened with new picture") { faces.images["1"]?.value == "1-2" }
        gate.release()
        try await until("retired account request returned") { model.active == 0 }
        try await settle(20)
        precondition(faces.images["1"]?.value == "1-2" && files(folder) == ["1.2"])
        faces.close()
    }

    static func keyValidation() async throws {
        let (faces, model, _, folder) = try fixture("keys")
        model.versions = ["c:15": "91", "16": "92", "999": "93"]
        model.extraVersions = ["999": "93", "c:15": "../../escape", "16": 92]
        for key in ["", "c:", "0", "-1", "../1", "c:../1", "c:1/2", "999999999999999999999", "c:15", "16"] { faces.want(key) }
        try await settle()
        precondition(model.questions == [["16", "c:15"]] && model.portraits.isEmpty && files(folder).isEmpty)
        model.extraVersions = [:]
        faces.changed()
        try await until("contact and group keys accepted") { faces.images.count == 2 }
        precondition(Set(model.portraits) == ["c:15", "16"] && faces.images["999"] == nil)
        faces.close()
    }
}
