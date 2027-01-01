import Foundation

@main @MainActor enum ThemesTests {
    static var checks = 0
    struct Failure: Error { let line: Int; let message: String }
    static func expect(_ value: @autoclosure () -> Bool, _ message: String, line: Int = #line) throws {
        checks += 1
        if !value() { throw Failure(line: line, message: message) }
    }
    static func until(_ condition: () -> Bool) async throws {
        for _ in 0..<1_000 { if condition() { return }; await Task.yield() }
        throw Failure(line: #line, message: "Synthetic operation did not start")
    }
    static func line(_ id: Int = 42, name: String = "Sample", picture: String = "", legacy: Bool = false) -> String {
        // Exact catalog.rs wire order: signed i32 colors, six fields per side, preserved empty fields.
        let light = ["-15654349", "-15654349,-12298906", "-1118482", "-1", picture]
        let dark = ["-16777216", "-16777216,-14540254", "-13421773", "-16777216", picture]
        return ([String(id), name] + light + (legacy ? [] : ["0,-16777216,0,0,0,0,0,-1,-16777216"])
            + dark + (legacy ? [] : ["0,-1,0,0,0,0,0,-1,-1"])).joined(separator: "\t")
    }
    static func folder() throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("theme-tests-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }
    static func main() async throws {
        try wireAndColors()
        try composerColors()
        try await cachedAndLazy()
        try await refreshAndFailures()
        try await coalescingAndAccounts()
        try await invalidatedCacheAndMissing()
        try await pictures()
        try await queuedPictures()
        print("Themes: \(checks) wire, palette, lifecycle, retry, privacy and media-policy checks passed")
    }

    static func composerColors() throws {
        func side(_ parts: [Int], back: [Int] = []) -> String {
            func wire(_ values: [Int]) -> String { values.map { String(Int32(truncatingIfNeeded: $0)) }.joined(separator: ",") }
            return ["-15569409", "-15064194", "", wire(back), "", wire(parts)].joined(separator: "\t")
        }
        func theme(_ light: [Int], _ dark: [Int], back: [Int] = []) -> ThemeData {
            ThemeData("7\tComposer\t" + side(light, back: back) + "\t" + side(dark, back: back))!
        }
        func palette(_ parts: [Int], dark: Bool = false, back: [Int] = []) -> ThemePalette {
            let source = theme(parts, parts, back: back)
            return ThemePalette(dark ? source.dark : source.light, dark: dark)
        }
        // The same pale header, white composer and translucent field as Android's ThemeViewTest.
        let lightParts = [0xffebf0a8, 0xff112211, 0xffecf0b0, 0xff6b9f4b, 0xffffffff, 0xff0000c0, 0x0d000000, 0xffffffff, 0]
        let darkParts = [-10323060, -1, -8336129, -8336129, -10326644, -8336129, -16777216, -1, -1]
        let source = theme(lightParts, darkParts, back: [0xffd7f5dd])
        let light = ThemePalette(source.light, dark: false), dark = ThemePalette(source.dark, dark: true)
        try expect(light.foot == 0xffffffff && light.footKeys == 0xff0000c0 && light.field == 0xfff2f2f2, "parts 4–6 match Android's composer, controls and alpha-composited field")
        try expect(dark.foot == 0xff626d8c && dark.footKeys == 0xff80ccff && dark.field == ThemePalette.black, "the shared Slate fixture keeps its named composer controls and black field")
        try expect(light.footInk == ThemePalette.black && light.fieldInk == ThemePalette.black && dark.fieldInk == ThemePalette.white, "typed text follows each field's ground, independent of the app appearance")
        let day = Look(source, dark: false), night = Look(source, dark: true)
        try expect(day.foot == light.foot && day.footKeys == light.footKeys && day.field == light.field && day.fieldInk == light.fieldInk, "the production composer and preview adapter carries the light palette")
        try expect(night.foot == dark.foot && night.field == dark.field && night.fieldHint == dark.fieldHint && night.mention == dark.mention, "the adapter also carries dark hints and mention colors")
        try expect(day.footScheme == .light && day.fieldScheme == .light && night.footScheme == .dark && night.fieldScheme == .dark, "embedded controls follow the appearance of their own surface")
        try expect(day.footKeyColor.argb == light.footKeys && day.fieldInkColor.argb == light.fieldInk && night.fieldHintColor.argb == dark.fieldHint, "SwiftUI receives the resolved composer and field colors")

        let empty = Array(repeating: 0, count: 9)
        for night in [false, true] {
            let bare = palette(empty, dark: night)
            try expect(bare.foot == (night ? 0xff1f1f1f : ThemePalette.white) && bare.field != bare.foot, "an unnamed field remains distinct in light and dark themes")
            let background = palette(empty, dark: night, back: [0xff1a237e, 0xffd7f5dd])
            try expect(background.foot == 0xff1a237e, "an unnamed composer follows the shared background fallback")
            let named = palette([-16777216, -1, -8355712, -15569409, -16777216, -12754433, -13619152, -1, -1], dark: night)
            try expect(named.foot == ThemePalette.black && named.field == 0xff303030, "Messenger Default's grey field remains visible on its black composer")
        }
        let translucent = palette([0, 0, 0, 0, 0x80000000, 0, 0x80ffffff, 0, 0], back: [ThemePalette.white])
        try expect(translucent.foot == 0xff7f7f7f && translucent.field == 0xffbfbfbf, "composer alpha is laid over the background before field alpha is laid over the composer")
        let opposite = theme([0, 0, 0, 0, ThemePalette.black, ThemePalette.white, ThemePalette.white, 0, 0], empty)
        let contrast = ThemePalette(opposite.light, dark: false), adapted = Look(opposite, dark: false)
        try expect(contrast.footKeys == ThemePalette.white && contrast.fieldKeys != contrast.footKeys && contrast.mention != contrast.footKeys, "controls and names inside an opposite field cannot disappear into it")
        try expect(adapted.bar == nil && adapted.footScheme == .dark && adapted.fieldScheme == .light, "composer-only components do not recolor the header or force the field into the bar's appearance")
        let photo = night.over(photo: "synthetic.jpg")
        try expect(photo.foot == night.foot && photo.field == night.field && photo.footKeys == night.footKeys, "a personal background keeps an already chosen theme's composer")
        for usual in [Look.usual, Look(color: 0x7436c9), Look.usual.over(photo: "synthetic.jpg")] {
            try expect(usual.foot == nil && usual.field == nil && usual.footScheme == nil && usual.fieldScheme == nil && usual.footKeyColor == usual.accent, "unthemed and local-color chats keep their system composer surfaces and accent")
        }

        // Deterministic named, transparent and absent components, beyond the curated examples.
        var seed: UInt64 = 19
        func next() -> Int {
            seed = seed &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return Int(Int32(truncatingIfNeeded: seed >> 32))
        }
        for trial in 0..<128 {
            let parts = (0..<9).map { _ in let value = next(); return value & 3 == 0 ? 0 : value }
            let value = palette(parts, dark: trial % 2 == 0, back: [next()])
            try expect([value.foot, value.field].allSatisfy { $0 >> 24 & 255 == 255 }, "composer and field grounds are opaque, trial \(trial)")
            try expect(ThemePalette.contrast(value.footInk, value.foot) >= 4.5 && ThemePalette.contrast(value.footDetail, value.foot) >= 4.5, "composer titles and quiet text remain readable, trial \(trial)")
            try expect(ThemePalette.contrast(value.fieldInk, value.field) >= 4.5 && ThemePalette.contrast(value.fieldHint, value.field) >= 4.5 && ThemePalette.contrast(value.mention, value.field) >= 4.5, "typed text, hints and mentions remain readable, trial \(trial)")
            try expect(ThemePalette.contrast(value.footKeys, value.foot) >= (parts[5] == 0 ? 3 : 1.5) && ThemePalette.contrast(value.fieldKeys, value.field) >= (parts[5] == 0 ? 3 : 1.5), "named and fallback controls meet the shared contrast rules on each surface, trial \(trial)")
        }
    }

    static func wireAndColors() throws {
        let theme = ThemeData(line(24_474_714_052_117_636))!
        try expect(theme.id == 24_474_714_052_117_636 && theme.light.own == [-15654349, -12298906], "64-bit IDs and signed colors survive the actual wire format")
        try expect(theme.light.parts.count == 9 && theme.dark.parts[1] == -1 && !theme.partial, "light and dark part offsets are distinct")
        let legacy = ThemeData(line(7, legacy: true))!
        try expect(legacy.partial && legacy.dark.plain == -16777216 && legacy.dark.parts == Array(repeating: 0, count: 9), "12-field legacy caches remain wearable and request an upgrade")
        try expect(ThemeData(line(name: "  "))?.label == "Custom theme", "unnamed themes get a usable accessible label")
        for bad in ["42\tDusk", line(0), line(-1), line().replacingOccurrences(of: "-15654349", with: "2147483648"), line().replacingOccurrences(of: "-15654349,-12298906", with: "-1,bad"), line().replacingOccurrences(of: "-15654349,-12298906", with: "-1,,-2")] {
            try expect(ThemeData(bad) == nil, "malformed numbers must not silently turn into a different appearance")
        }
        let bounded = line().replacingOccurrences(of: "-15654349,-12298906", with: Array(repeating: "-1", count: 32).joined(separator: ","))
        try expect(ThemeData(bounded)?.light.own.count == 16, "gradients have the core's 16-stop bound")
        try expect(ThemeData(line().replacingOccurrences(of: "-15654349,-12298906", with: "-1,-2,"))?.light.own == [-1, -2], "old trailing commas are supported")
        let list = ThemeData.list([line(1), "broken", line(2), line(1, name: "New")])
        try expect(list.map(\.id) == [1, 2] && list[0].name == "New", "duplicate server IDs have stable order and one SwiftUI identity")
        let light = ThemePalette(theme.light, dark: false), dark = ThemePalette(theme.dark, dark: true)
        try expect(light.groundInk == ThemePalette.black && dark.groundInk == ThemePalette.white, "the named title determines legible ground text in each palette")
        try expect(light.own.ink == ThemePalette.white && light.own.colors[0] == 0xff112233, "a theme's readable named text preserves its real bubble colors")
        let look = Look(theme, dark: false), night = Look(theme, dark: true)
        try expect(look.theme == theme.id && look.own == light.own && night.other == dark.other, "the production SwiftUI look adapter uses resolved light and dark palettes")
        try expect(look.bar != nil && look.barScheme == .light && night.barScheme == .dark, "the actual header scheme follows the selected theme's colors")
        let photo = night.over(photo: "synthetic.jpg")
        try expect(photo.photo == "synthetic.jpg" && photo.picture.isEmpty && photo.groundInk.argb == ThemePalette.white && photo.own == night.own, "a local photo replaces only the background, retaining bubbles and readable ground text")
        try expect(Look.usual.plain && Look(color: 0x0060df).theme == 0, "default and local-color fallback remain independent of server themes")
        let gradient = ThemePalette.fill([0xff000000, 0xffffffff])
        try expect(ThemePalette.lowest(gradient.ink, gradient.colors) >= 4.5, "ordinary text is readable through gradient interiors, not only at stops")
        let name = ThemeData.pictureName("https://scontent.xx.fbcdn.net/a?secret=synthetic")
        try expect(!name.contains("secret") && !name.contains("/") && name == ThemeData.pictureName("https://scontent.xx.fbcdn.net/a?secret=synthetic"), "private artwork keys are stable opaque file names")
    }

    static func cachedAndLazy() async throws {
        let folder = try folder(); defer { try? FileManager.default.removeItem(at: folder) }
        let model = Model(), looks = Looks(); looks.model = model; looks.open(folder)
        model.answer = { op, _ in ["ok": true, "lines": op == "worn_themes" ? [line(77)] : [line(42, legacy: true)]] }
        await looks.load(needing: 77)
        try expect(looks.themes.map(\.id) == [42] && looks.theme(77)?.id == 77 && looks.unlisted.map(\.id) == [77], "cached custom themes display without being mixed into the shared catalog")
        try expect(model.count("themes", refresh: true) == 0 && model.count("one_theme") == 0, "offline opening asks nothing remotely")
        model.online = true
        model.answer = { op, fields in
            if op == "one_theme" { return ["lines": [line(fields["theme"] as! Int)]] }
            return ["lines": [line(42)]]
        }
        await looks.load(needing: 42)
        try expect(looks.theme(42)?.partial == false && model.count("one_theme") == 1 && model.count("themes", refresh: true) == 0, "legacy appearance upgrades by ID without fetching the entire picker")
        await looks.load(needing: 99)
        try expect(looks.theme(99)?.id == 99 && model.count("one_theme") == 2, "an unlisted chat theme resolves even after another theme was fetched")
        let before = model.requests.count
        await looks.load(needing: 99)
        try expect(model.requests.count == before, "complete cached themes remain lazy")
        try expect(model.requests.filter { $0.0 == "one_theme" }.allSatisfy(\.2), "network theme reads always use the slow bridge queue")
        looks.changed()
        await looks.load(needing: 99)
        try expect(model.count("worn_themes") == 2, "sync appearance invalidation rereads saved themes")
    }

    static func refreshAndFailures() async throws {
        let folder = try folder(); defer { try? FileManager.default.removeItem(at: folder) }
        var time = Date(timeIntervalSince1970: 1_000)
        let model = Model(), looks = Looks(now: { time }); looks.model = model; looks.open(folder)
        model.answer = { _, _ in ["lines": [line(1)]] }
        await looks.load(choosing: true)
        try expect(looks.issue?.contains("Connect") == true && !looks.reading, "offline picker explains how to get more themes")
        model.online = true
        model.answer = { op, fields in
            if op == "themes", fields["refresh"] as? Bool == true { throw Engine.Refused(code: "fetch") }
            return ["lines": [line(1)]]
        }
        await looks.load(choosing: true)
        try expect(looks.themes.map(\.id) == [1] && looks.issue != nil && !looks.reading, "network failure preserves useful cache and offers an error")
        await looks.load(choosing: true)
        try expect(model.count("themes", refresh: true) == 1, "automatic failure retry is bounded")
        model.answer = { _, _ in ["lines": [line(2)]] }
        await looks.load(choosing: true, retry: true)
        try expect(looks.themes.map(\.id) == [2] && looks.issue == nil, "explicit retry is immediate and clears stale failure")
        await looks.load(choosing: true)
        try expect(model.count("themes", refresh: true) == 2, "a recent successful catalog is reused")
        model.online = false; await looks.load(choosing: true)
        model.online = true
        await looks.load(choosing: true)
        try expect(model.count("themes", refresh: true) == 3 && looks.issue == nil, "a rapid reconnect refreshes successfully without leaving the offline message behind")
        time += 301
        model.answer = { _, _ in ["lines": [String]()] }
        await looks.load(choosing: true)
        try expect(looks.themes.map(\.id) == [2] && looks.issue != nil, "an empty or malformed server catalog is not a successful permanent refresh")
        model.online = false; await looks.load(choosing: true)
        model.online = true
        model.answer = { _, _ in ["lines": [line(3)]] }
        await looks.load(choosing: true)
        try expect(looks.themes.map(\.id) == [3], "reconnect retries a failed catalog immediately")
        model.answer = { _, _ in ["lines": [line(111)]] }
        await looks.load(needing: 222)
        try expect(looks.theme(222) == nil && looks.themeIssues[222] != nil, "a one-theme response for another ID is rejected")
        model.answer = { _, _ in ["lines": [line(222)]] }
        await looks.load(needing: 222, retry: true)
        try expect(looks.theme(222)?.id == 222 && looks.themeIssues[222] == nil, "missing-theme failure is explicitly retryable")
        model.answer = { _, _ in ["lines": ["not a theme"]] }
        await looks.load(choosing: true, retry: true)
        try expect(looks.themes.map(\.id) == [3] && looks.issue != nil && !looks.reading, "a syntactically valid but unusable bridge answer cannot erase the last good list")
        model.answer = { _, _ in ["wrong_key": [line(4)]] }
        await looks.load(choosing: true, retry: true)
        try expect(looks.themes.map(\.id) == [3] && looks.issue != nil, "wrong JSON response shape is a visible retryable failure")
    }

    static func invalidatedCacheAndMissing() async throws {
        let folder = try folder(); defer { try? FileManager.default.removeItem(at: folder) }
        let model = Model(), looks = Looks(), gate = ThemeGate(); looks.model = model; looks.open(folder)
        var delayed = true
        model.answer = { op, _ in
            if op == "themes", delayed { delayed = false; return try await gate.read() }
            if op == "worn_themes" { return ["lines": [line(55)]] }
            return ["lines": [line(42)]]
        }
        let oldRead = Task { await looks.load() }
        try await until { gate.waiting }
        looks.changed()
        let newRead = Task { await looks.load(needing: 55) }
        gate.answer(["lines": [line(41)]])
        await oldRead.value; await newRead.value
        try expect(looks.themes.map(\.id) == [42] && looks.theme(55) != nil && model.count("themes", refresh: false) == 2, "an appearance change during a cached read triggers one new read rather than losing invalidation")
        await looks.load(needing: 66)
        try expect(looks.themeIssues[66] != nil, "missing offline theme has an actionable state")
        model.online = true
        model.answer = { op, _ in
            if op == "one_theme" { return try await gate.read() }
            return ["lines": [String]()]
        }
        let one = Task { await looks.load(needing: 66) }
        try await until { gate.waiting }
        let two = Task { await looks.load(needing: 66) }
        for _ in 0..<10 { await Task.yield() }
        try expect(model.count("one_theme") == 1, "the same missing theme coalesces across consumers")
        gate.answer(["lines": [line(66)]])
        await one.value; await two.value
        try expect(looks.theme(66)?.id == 66 && looks.themeIssues[66] == nil, "one completed theme load updates all waiting consumers")
        let saved = await looks.keepPhoto(Data("image".utf8))
        try expect(saved?.hasSuffix(".jpg") == true, "local photos still save beside themes")
        await looks.showPhoto(saved!)
        try expect(looks.photo?.name == saved, "local photos still display")
        looks.dropPhoto(saved!)
        try expect(looks.photo == nil, "removing a local photo clears its displayed copy")
        let sentinel = folder.appendingPathComponent("private-sentinel")
        try Data("image".utf8).write(to: sentinel)
        looks.dropPhoto("../private-sentinel")
        await looks.showPhoto("../private-sentinel")
        try expect(FileManager.default.fileExists(atPath: sentinel.path) && looks.photo == nil, "stored photo names cannot escape their own directory")
    }

    static func coalescingAndAccounts() async throws {
        let first = try folder(), second = try folder()
        defer { try? FileManager.default.removeItem(at: first); try? FileManager.default.removeItem(at: second) }
        let model = Model(), looks = Looks(), gate = ThemeGate(); looks.model = model; looks.open(first); model.online = true
        model.answer = { op, fields in
            if op == "themes", fields["refresh"] as? Bool == true { return try await gate.read() }
            return ["lines": [String]()]
        }
        let a = Task { await looks.load(choosing: true) }
        try await until { gate.waiting }
        let b = Task { await looks.load(choosing: true) }
        for _ in 0..<10 { await Task.yield() }
        try expect(model.count("themes", refresh: true) == 1 && looks.reading, "overlapping picker requests share one catalog operation")
        looks.close(); model.accountGeneration += 1; looks.open(second)
        gate.answer(["lines": [line(500)]])
        await a.value; await b.value
        try expect(looks.themes.isEmpty && !looks.reading, "late catalog work cannot populate a switched account or leave a spinner")
        model.answer = { _, _ in ["lines": [line(600)]] }
        await looks.load(choosing: true)
        try expect(looks.themes.map(\.id) == [600], "old task cleanup cannot cancel the new account's load")
    }

    static func pictures() async throws {
        let folder = try folder(); defer { try? FileManager.default.removeItem(at: folder) }
        let model = Model(), looks = Looks(); looks.model = model; looks.open(folder); model.online = true; model.sparing = true
        let address = "https://scontent.xx.fbcdn.net/synthetic.jpg"
        model.answer = { op, fields in
            if op == "theme_picture" { try Data("image".utf8).write(to: URL(fileURLWithPath: fields["to"] as! String)); return [:] }
            return ["lines": [String]()]
        }
        await looks.want(address, theme: 42)
        try expect(model.count("theme_picture") == 0 && looks.pictureIssues[address]?.contains("Data saver") == true, "automatic theme media honors Data saver")
        await looks.want(address, theme: 42, automatic: false)
        try expect(model.count("theme_picture") == 1 && looks.pictures[address] != nil && looks.pictureIssues[address] == nil, "an explicit background tap permits download and clears its error")
        let path = model.requests.first { $0.0 == "theme_picture" }!.1["to"] as! String
        try expect(path.hasPrefix(folder.appendingPathComponent("theme-pictures").path), "artwork staging remains under the private account folder")
        looks.close(); looks.open(folder); model.online = false
        await looks.want(address)
        try expect(looks.pictures[address] != nil && model.count("theme_picture") == 1, "saved artwork is reused offline and under Data saver")
        model.online = true; model.sparing = false
        let expired = address + "?expired", fresh = address + "?fresh"
        model.answer = { op, _ in
            if op == "theme_picture" { throw Engine.Refused(code: "fetch") }
            if op == "one_theme" { return ["lines": [line(42, picture: fresh)]] }
            return ["lines": [String]()]
        }
        await looks.want(expired, theme: 42)
        try expect(looks.pictureIssues[expired] != nil && looks.theme(42)?.light.picture == fresh && model.count("one_theme") == 1, "expired artwork refreshes only its theme to obtain a new address")
        await looks.want(expired, theme: 42)
        try expect(model.count("theme_picture") == 2, "failed artwork is not retried in a render loop")
        model.answer = { op, fields in
            if op == "theme_picture" { try Data("invalid image".utf8).write(to: URL(fileURLWithPath: fields["to"] as! String)); return [:] }
            return ["lines": [String]()]
        }
        let malformed = address + "?malformed"
        await looks.want(malformed)
        try expect(looks.pictures[malformed] == nil && looks.pictureIssues[malformed] != nil, "a successful bridge response with unreadable bytes is a visible image failure")
        try expect(!FileManager.default.fileExists(atPath: folder.appendingPathComponent("theme-pictures").appendingPathComponent(ThemeData.pictureName(malformed)).path), "undecodable bytes never replace usable cached artwork")
        let latePolicy = address + "?late-policy"
        model.answer = { op, fields in
            if op == "theme_picture" {
                model.sparing = true
                try Data("image".utf8).write(to: URL(fileURLWithPath: fields["to"] as! String)); return [:]
            }
            return ["lines": [String]()]
        }
        await looks.want(latePolicy)
        try expect(looks.pictures[latePolicy] == nil && looks.pictureIssues[latePolicy]?.contains("Data saver") == true, "Data saver is rechecked after the asynchronous bridge returns")
        model.sparing = false
        let gate = ThemeGate()
        model.answer = { op, fields in
            if op == "theme_picture" { _ = try await gate.read(); try Data("image".utf8).write(to: URL(fileURLWithPath: fields["to"] as! String)); return [:] }
            return ["lines": [String]()]
        }
        let pending = Task { await looks.want(fresh) }
        try await until { gate.waiting }
        looks.close(); model.accountGeneration += 1
        gate.answer([:]); await pending.value
        try expect(looks.pictures.isEmpty && looks.pictureIssues.isEmpty, "late image downloads cannot repopulate a signed-out account")
        let remains = try FileManager.default.contentsOfDirectory(atPath: folder.appendingPathComponent("theme-pictures").path)
        try expect(!remains.contains { $0.hasSuffix(".download") }, "temporary background bytes are removed even after account teardown")
    }

    static func queuedPictures() async throws {
        for close in [false, true] {
            let folder = try folder(); defer { try? FileManager.default.removeItem(at: folder) }
            let model = Model(), looks = Looks(); looks.model = model; looks.open(folder); model.online = true
            let gates = (0..<5).map { _ in ThemeGate() }
            model.answer = { op, fields in
                if op == "theme_picture" {
                    let address = fields["address"] as! String
                    let index = Int(address.suffix(1))!
                    _ = try await gates[index].read()
                    try Data("image".utf8).write(to: URL(fileURLWithPath: fields["to"] as! String))
                    return [:]
                }
                return ["lines": [String]()]
            }
            let tasks = (0..<5).map { index in Task { await looks.want("https://scontent.xx.fbcdn.net/art\(index)") } }
            try await until { model.count("theme_picture") == 3 }
            for _ in 0..<10 { await Task.yield() }
            try expect(model.count("theme_picture") == 3, "artwork is bounded before entering the shared bridge queue")
            if close { looks.close(); model.accountGeneration += 1 }
            else { model.sparing = true }
            for gate in gates where gate.waiting { gate.answer([:]) }
            for task in tasks { await task.value }
            try expect(model.count("theme_picture") == 3 && looks.pictures.isEmpty, "queued artwork cannot start after Data saver or account teardown")
            if !close {
                try expect(looks.pictureIssues.count == 5, "queued automatic downloads explain a later Data saver restriction")
            }
        }
    }
}
