import Foundation
#if !THEME_HOST_TESTS
import SwiftUI
#endif

/// The themes of the chats: what each one named, and how it looks in light and dark.
@MainActor final class Looks: ObservableObject {
    typealias Theme = ThemeData
    private struct Work { let token: UUID; let task: Task<Void, Never> }

    weak var model: Model?
    @Published private(set) var themes: [Theme] = []
    @Published private(set) var worn: [Int: Theme] = [:]
    @Published private(set) var pictures: [String: UIImage] = [:]
    @Published private(set) var reading = false
    @Published private(set) var issue: String?
    @Published private(set) var themeIssues: [Int: String] = [:]
    @Published private(set) var pictureIssues: [String: String] = [:]
    /// An appearance change also rereads an open conversation's theme ID.
    @Published private(set) var revision = 0
    /// The photo behind the chat that was opened last.
    @Published private(set) var photo: (name: String, image: UIImage)?
    private let now: () -> Date
    private var generation = 0, cached = false
    private var folder: URL?, artwork: URL?
    private var cacheWork: Work?, catalogWork: Work?
    private var oneWork: [Int: Work] = [:], pictureWork: [String: Work] = [:]
    private var catalogRead: Date?, catalogAttempt: Date?
    private var oneAttempt: [Int: Date] = [:], pictureAttempt: [String: Date] = [:]
    private var pictureOrder: [String] = []
    private var pictureSlots = Set<UUID>()
    private var pictureWaiters: [(UUID, CheckedContinuation<Bool, Never>)] = []
    private var connected = false, session: Int?

    init(now: @escaping () -> Date = Date.init) { self.now = now }

    /// Photos lie in the folder of the account, which is not backed up and goes at sign-out.
    func open(_ account: URL) {
        close()
        folder = account.appendingPathComponent("chat-photos", isDirectory: true)
        artwork = account.appendingPathComponent("theme-pictures", isDirectory: true)
        for directory in [folder, artwork].compactMap({ $0 }) {
            try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        }
    }

    func close() {
        generation += 1
        cacheWork?.task.cancel(); catalogWork?.task.cancel()
        for work in oneWork.values { work.task.cancel() }
        for work in pictureWork.values { work.task.cancel() }
        for (_, next) in pictureWaiters { next.resume(returning: false) }
        pictureWaiters = []; pictureSlots = []
        cacheWork = nil; catalogWork = nil; oneWork = [:]; pictureWork = [:]
        (themes, worn, pictures, pictureOrder, photo) = ([], [:], [:], [], nil)
        (folder, artwork, cached, connected, session) = (nil, nil, false, false, nil)
        (catalogRead, catalogAttempt, oneAttempt, pictureAttempt) = (nil, nil, [:], [:])
        (issue, themeIssues, pictureIssues, reading) = (nil, [:], [:], false)
        revision += 1
    }

    func changed() { cached = false; revision += 1 }

    func theme(_ id: Int) -> Theme? { worn[id] ?? themes.first { $0.id == id } }
    var unlisted: [Theme] { worn.values.filter { one in !themes.contains { $0.id == one.id } }.sorted { $0.id < $1.id } }

    private func valid(_ mine: Int, _ account: Int, _ model: Model) -> Bool {
        mine == generation && folder != nil && model.isCurrentAccount(account) && !Task.isCancelled
    }

    private func connection(_ model: Model) {
        if model.online && (!connected || session != model.session) {
            catalogRead = nil; catalogAttempt = nil; oneAttempt = [:]; pictureAttempt = [:]
        }
        connected = model.online
        session = model.session
    }

    /// Keeps a smaller copy of a photo and says its name.
    func keepPhoto(_ data: Data) async -> String? {
        let mine = generation
        guard let folder, let image = await Pictures.load(data, edge: 2400), mine == generation, !Task.isCancelled,
              let jpeg = image.jpegData(compressionQuality: 0.88) else { return nil }
        let name = UUID().uuidString + ".jpg"
        do {
            #if THEME_HOST_TESTS
            try jpeg.write(to: folder.appendingPathComponent(name), options: .atomic)
            #else
            try jpeg.write(to: folder.appendingPathComponent(name), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            #endif
            return name
        } catch { return nil }
    }

    private func photoFile(_ name: String) -> URL? {
        guard !name.isEmpty, name == (name as NSString).lastPathComponent, name != ".", name != ".." else { return nil }
        return folder?.appendingPathComponent(name)
    }

    func dropPhoto(_ name: String) {
        if photo?.name == name { photo = nil }
        if let file = photoFile(name) { try? FileManager.default.removeItem(at: file) }
    }

    func showPhoto(_ name: String) async {
        guard photo?.name != name, let file = photoFile(name) else { return }
        let mine = generation
        guard let image = await Pictures.load(file, edge: 2400), mine == generation, !Task.isCancelled else { return }
        photo = (name, image)
    }

    /// The list kept on this device first. The server's only when a theme is missing from it or it is to be chosen from.
    func load(needing id: Int? = nil, choosing: Bool = false, retry: Bool = false) async {
        guard let model, folder != nil, model.isCurrentAccount(model.accountGeneration) else { return }
        let mine = generation, account = model.accountGeneration
        connection(model)
        await readCached(model)
        guard valid(mine, account, model) else { return }
        if choosing { await catalog(model, force: retry) }
        guard valid(mine, account, model) else { return }
        if let id, id > 0, theme(id) == nil || theme(id)?.partial == true || retry {
            await one(id, model, force: retry)
        } else if let id, theme(id) != nil {
            themeIssues[id] = nil
        }
    }

    private func readCached(_ model: Model) async {
        if let work = cacheWork {
            let mine = generation, account = model.accountGeneration
            await work.task.value
            if valid(mine, account, model) && !cached { await readCached(model) }
            return
        }
        guard !cached else { return }
        let mine = generation, account = model.accountGeneration, version = revision, token = UUID()
        let task = Task { @MainActor in
            defer { if mine == generation && cacheWork?.token == token { cacheWork = nil } }
            // Both are local reads, including before a live session exists.
            for operation in ["themes", "worn_themes"] {
                do {
                    let row = try await model.ask(operation, operation == "themes" ? ["refresh": false] : [:])
                    guard valid(mine, account, model) else { return }
                    guard let lines = row["lines"] as? [String] else { throw Engine.Refused(code: "answer") }
                    let found = Theme.list(lines)
                    if operation == "themes" {
                        if !found.isEmpty { themes = found }
                    } else {
                        for theme in found { worn[theme.id] = theme }
                    }
                } catch {
                    guard valid(mine, account, model) else { return }
                    if operation == "themes" { issue = "Saved themes couldn’t be read. Refresh to try again." }
                }
            }
            if valid(mine, account, model), version == revision { cached = true }
        }
        cacheWork = Work(token: token, task: task)
        await task.value
    }

    private func catalog(_ model: Model, force: Bool) async {
        if let work = catalogWork { await work.task.value; return }
        guard model.online else { issue = "Connect to load more themes. Saved themes and colors still work."; return }
        if !force {
            if let catalogRead, now().timeIntervalSince(catalogRead) < 300 { return }
            if let catalogAttempt, now().timeIntervalSince(catalogAttempt) < 30 { return }
        }
        catalogAttempt = now()
        let mine = generation, account = model.accountGeneration, token = UUID()
        reading = true
        let task = Task { @MainActor in
            defer { if mine == generation && catalogWork?.token == token { reading = false; catalogWork = nil } }
            do {
                let row = try await model.ask("themes", ["refresh": true], slow: true)
                guard valid(mine, account, model) else { return }
                guard let lines = row["lines"] as? [String] else { throw Engine.Refused(code: "answer") }
                let found = Theme.list(lines)
                guard !found.isEmpty else { throw Engine.Refused(code: "answer") }
                themes = found
                catalogRead = now()
                issue = nil
            } catch {
                guard valid(mine, account, model) else { return }
                issue = "Themes couldn’t be refreshed. Your saved themes are still available. Try again."
            }
        }
        catalogWork = Work(token: token, task: task)
        await task.value
    }

    private func one(_ id: Int, _ model: Model, force: Bool = false) async {
        if let work = oneWork[id] { await work.task.value; return }
        guard model.online else { themeIssues[id] = "Connect to load this chat’s theme."; return }
        if !force, let tried = oneAttempt[id], now().timeIntervalSince(tried) < 60 { return }
        oneAttempt[id] = now()
        let mine = generation, account = model.accountGeneration, token = UUID()
        let task = Task { @MainActor in
            defer { if mine == generation && oneWork[id]?.token == token { oneWork[id] = nil } }
            do {
                let row = try await model.ask("one_theme", ["theme": id], slow: true)
                guard valid(mine, account, model) else { return }
                guard let lines = row["lines"] as? [String], let found = Theme.list(lines).first(where: { $0.id == id }) else {
                    throw Engine.Refused(code: "answer")
                }
                worn[id] = found
                themeIssues[id] = nil
            } catch {
                guard valid(mine, account, model) else { return }
                themeIssues[id] = "This chat’s theme couldn’t be loaded. Try again when connected."
            }
        }
        oneWork[id] = Work(token: token, task: task)
        await task.value
    }

    /// Saved backgrounds work offline; Data saver pauses automatic image downloads.
    func want(_ address: String, theme id: Int = 0, automatic: Bool = true) async {
        guard !address.isEmpty, pictures[address] == nil, let model, let artwork,
              model.isCurrentAccount(model.accountGeneration) else { return }
        connection(model)
        if let work = pictureWork[address] {
            let mine = generation, account = model.accountGeneration
            await work.task.value
            if !automatic, valid(mine, account, model), pictures[address] == nil {
                await want(address, theme: id, automatic: false)
            }
            return
        }
        let mine = generation, account = model.accountGeneration, token = UUID()
        let task = Task { @MainActor in
            defer { if mine == generation && pictureWork[address]?.token == token { pictureWork[address] = nil } }
            let kept = artwork.appendingPathComponent(Theme.pictureName(address))
            if FileManager.default.fileExists(atPath: kept.path), let image = await Pictures.load(kept, edge: 1600) {
                guard valid(mine, account, model) else { return }
                hold(image, address); return
            }
            guard valid(mine, account, model) else { return }
            guard model.online else { pictureIssues[address] = "Connect to download this background."; return }
            guard !automatic || !model.sparing else { pictureIssues[address] = "Background download paused by Data saver."; return }
            if automatic, let tried = pictureAttempt[address], now().timeIntervalSince(tried) < 30 { return }
            // Bound optional artwork before it reaches Engine's shared queue, and recheck policy after waiting.
            let slot = UUID()
            guard await reservePicture(slot) else { return }
            defer { releasePicture(slot) }
            guard valid(mine, account, model), model.online else { return }
            guard !automatic || !model.sparing else { pictureIssues[address] = "Background download paused by Data saver."; return }
            pictureAttempt[address] = now()
            let to = artwork.appendingPathComponent(UUID().uuidString + ".download")
            defer { try? FileManager.default.removeItem(at: to) }
            do {
                _ = try await model.ask("theme_picture", ["address": address, "to": to.path], slow: true)
                guard valid(mine, account, model) else { return }
                guard !automatic || !model.sparing else { pictureIssues[address] = "Background download paused by Data saver."; return }
                guard let image = await Pictures.load(to, edge: 1600) else { throw Engine.Refused(code: "image") }
                guard valid(mine, account, model) else { return }
                guard !automatic || !model.sparing else { pictureIssues[address] = "Background download paused by Data saver."; return }
                try? FileManager.default.removeItem(at: kept)
                try FileManager.default.moveItem(at: to, to: kept)
                hold(image, address)
                trimArtwork(artwork)
            } catch {
                guard valid(mine, account, model) else { return }
                pictureIssues[address] = "The background couldn’t be downloaded. Tap to try again."
                // An expired image address is repaired by refreshing just its theme.
                if id > 0 { await one(id, model) }
            }
        }
        pictureWork[address] = Work(token: token, task: task)
        await task.value
    }

    private func reservePicture(_ id: UUID) async -> Bool {
        if pictureSlots.count < 3 { pictureSlots.insert(id); return true }
        return await withCheckedContinuation { pictureWaiters.append((id, $0)) }
    }

    private func releasePicture(_ id: UUID) {
        guard pictureSlots.remove(id) != nil, !pictureWaiters.isEmpty else { return }
        let (next, continuation) = pictureWaiters.removeFirst()
        pictureSlots.insert(next)
        continuation.resume(returning: true)
    }

    private func hold(_ image: UIImage, _ address: String) {
        pictureOrder.removeAll { $0 == address }
        pictureOrder.append(address)
        pictures[address] = image
        pictureIssues[address] = nil
        while pictureOrder.count > 12 { pictures[pictureOrder.removeFirst()] = nil }
    }

    private func trimArtwork(_ folder: URL) {
        let keys: Set<URLResourceKey> = [.contentModificationDateKey, .fileSizeKey]
        let files = ((try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: Array(keys))) ?? [])
            .filter { $0.pathExtension == "image" }
            .sorted { ((try? $0.resourceValues(forKeys: keys).contentModificationDate) ?? .distantPast) > ((try? $1.resourceValues(forKeys: keys).contentModificationDate) ?? .distantPast) }
        var bytes = 0
        for (at, file) in files.enumerated() {
            bytes += (try? file.resourceValues(forKeys: keys).fileSize) ?? 0
            if at >= 40 || bytes > 48 * 1024 * 1024 { try? FileManager.default.removeItem(at: file) }
        }
    }
}

/// How one chat looks: its bubbles, their words and what lies behind them.
struct Look: Equatable {
    typealias Fill = ThemePalette.Fill

    var own: Fill
    var other: Fill?
    var back: [Int] = []
    var picture = ""
    /// A photo of the person's own, on this device.
    var photo = ""
    var emoji = "👍"
    var theme = 0
    var bar: Int?
    var barInk: Int?
    var barDetail: Int?
    var keys: Int?
    var foot: Int?
    var footInk: Int?
    var footDetail: Int?
    var footKeys: Int?
    var field: Int?
    var fieldInk: Int?
    var fieldHint: Int?
    var fieldKeys: Int?
    var mention: Int?
    private var ground: Int?

    var accent: Color { Color(argb: own.colors[0]) }
    var ownInk: Color { Color(argb: own.ink) }
    var otherInk: Color { other.map { Color(argb: $0.ink) } ?? .primary }
    /// Words straight on the background.
    var groundInk: Color { ground.map { Color(argb: $0) } ?? .secondary }
    var keyColor: Color { keys.map { Color(argb: $0) } ?? accent }
    var footInkColor: Color { footInk.map { Color(argb: $0) } ?? .primary }
    var footDetailColor: Color { footDetail.map { Color(argb: $0) } ?? .secondary }
    var footKeyColor: Color { footKeys.map { Color(argb: $0) } ?? accent }
    var fieldInkColor: Color { fieldInk.map { Color(argb: $0) } ?? .primary }
    var fieldHintColor: Color { fieldHint.map { Color(argb: $0) } ?? .secondary }
    var fieldKeyColor: Color { fieldKeys.map { Color(argb: $0) } ?? accent }
    var mentionColor: Color { mention.map { Color(argb: $0) } ?? accent }
    var barScheme: ColorScheme? { bar.map { ThemePalette.better([$0]) == Self.white ? .dark : .light } }
    var footScheme: ColorScheme? { foot.map { ThemePalette.better([$0]) == Self.white ? .dark : .light } }
    var fieldScheme: ColorScheme? { field.map { ThemePalette.better([$0]) == Self.white ? .dark : .light } }
    var plain: Bool { back.isEmpty && picture.isEmpty }

    static let usual = Look(own: Fill(colors: [0xff0064e0], ink: white))
    static let white = 0xffffffff, black = 0xff000000

    init(own: Fill) { self.own = own }

    init(_ theme: Looks.Theme, dark: Bool) {
        let colors = ThemePalette(dark ? theme.dark : theme.light, dark: dark)
        own = colors.own
        other = colors.other
        back = colors.back
        picture = colors.picture
        self.theme = theme.id
        bar = colors.coloredBar ? colors.bar : nil
        barInk = colors.coloredBar ? colors.barInk : nil
        barDetail = colors.coloredBar ? colors.barDetail : nil
        keys = colors.keys
        foot = colors.foot
        footInk = colors.footInk
        footDetail = colors.footDetail
        footKeys = colors.footKeys
        field = colors.field
        fieldInk = colors.fieldInk
        fieldHint = colors.fieldHint
        fieldKeys = colors.fieldKeys
        mention = colors.mention
        ground = colors.groundInk
    }

    /// One color of our own bubbles, as an older chat colors them.
    init(color: Int) { own = ThemePalette.fill([color]) }

    static let colors = [(0x0060df, "Ocean blue"), (0x7436c9, "Violet"), (0xb62061, "Berry"), (0x006c58, "Pine"), (0xb3410a, "Sunset"), (0x343a48, "Graphite")]

    /// The same with a photo behind the messages. It is dimmed, and white words go on it.
    func over(photo: String) -> Look {
        var look = self
        (look.back, look.picture, look.photo) = ([0xff2a2a2a], "", photo)
        look.ground = Self.white
        return look
    }

    static func better(_ stops: [Int]) -> Int { ThemePalette.better(stops) }
}

#if !THEME_HOST_TESTS
extension Color {
    static let pigeon = Color(red: 0, green: 100 / 255, blue: 224 / 255)
    static let incoming = Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(white: 0.2, alpha: 1) : UIColor(red: 239 / 255, green: 240 / 255, blue: 242 / 255, alpha: 1) })

    init(argb: Int) {
        self.init(red: Double(argb >> 16 & 0xff) / 255, green: Double(argb >> 8 & 0xff) / 255, blue: Double(argb & 0xff) / 255)
    }
}
#endif
