import Darwin
import ImageIO
import SwiftUI

/// Profile and group pictures. Visible pictures stay decoded; recent ones have a bounded cache.
/// The one shown stays until its successor is there, so refreshes never blink.
@MainActor final class Faces: ObservableObject {
    @MainActor final class Picture: ObservableObject {
        @Published private(set) var image: UIImage?
        init(_ image: UIImage?) { _image = Published(wrappedValue: image) }
        fileprivate func show(_ image: UIImage?) {
            if self.image !== image { self.image = image }
        }
    }
    private struct Watch { weak var picture: Picture? }
    private struct Index: Sendable { var held: [String: String] = [:]; var saved: [String: Date] = [:] }
    private struct Work { let token: UUID; let task: Task<Void, Never> }
    private struct Miss { let version: String; let at: Date }
    private static let batchSize = 64, downloads = 4
    private static let lifetime: TimeInterval = 24 * 60 * 60

    weak var model: Model?
    // Publishing this dictionary would redraw every avatar for each completed picture.
    private(set) var images: [String: UIImage] = [:]
    private var watches: [String: Watch] = [:], recent: [String: Int] = [:]
    private var access = 0
    private let memoryLimit: Int
    /// The version on disk by key, as in the file names.
    private var held: [String: String] = [:]
    private var saved: [String: Date] = [:]
    private var folder: URL?
    private var wanted: [String: Int] = [:], expected: [String: String] = [:], pending: [String: String] = [:]
    private var reading: [String: Work] = [:], loading: [String: Work] = [:], failed: [String: Miss] = [:]
    private var indexing: Work?, asking: Work?, retrying: Task<Void, Never>?
    private var generation = 0, revision = 0
    private var session: Int?
    private let now: () -> Date

    init(memoryLimit: Int = 64, now: @escaping () -> Date = Date.init) {
        self.memoryLimit = max(0, memoryLimit); self.now = now
    }

    /// Views observe only their own key. Weak references keep recycled rows from owning the cache.
    func picture(_ key: String) -> Picture {
        if let picture = watches[key]?.picture { return picture }
        let picture = Picture(images[key])
        watches[key] = Watch(picture: picture)
        return picture
    }

    private func touch(_ key: String) {
        guard images[key] != nil else { return }
        access += 1; recent[key] = access
    }

    private func show(_ image: UIImage, for key: String) {
        images[key] = image; touch(key)
        watches[key]?.picture?.show(image)
        trim()
    }

    private func trim() {
        let excess = images.count - memoryLimit
        if excess > 0 {
            let oldest = recent.filter { wanted[$0.key] == nil }.sorted { $0.value < $1.value }.prefix(excess)
            for (key, _) in oldest {
                images[key] = nil; recent[key] = nil
                // A recycled SwiftUI row can still retain its observable picture offscreen.
                watches[key]?.picture?.show(nil)
            }
        }
        watches = watches.filter { $0.value.picture != nil }
    }

    func open(_ account: URL) {
        close()
        let folder = account.appendingPathComponent("faces", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        self.folder = folder
        let mine = generation, token = UUID()
        let task = Task { [weak self] in
            let index = await Task.detached(priority: .utility) { Self.index(folder) }.value
            guard let self, generation == mine, self.folder == folder, !Task.isCancelled else { return }
            held = index.held; saved = index.saved; indexing = nil
            for key in wanted.keys { read(key) }
            schedule()
        }
        indexing = Work(token: token, task: task)
    }

    nonisolated private static func index(_ folder: URL) -> Index {
        var index = Index()
        let fields: Set<URLResourceKey> = [.isRegularFileKey, .contentModificationDateKey]
        for file in (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: Array(fields))) ?? [] {
            let parts = file.lastPathComponent.split(separator: ".", omittingEmptySubsequences: false)
            guard parts.count == 2, let key = Self.key(String(parts[0])), Self.version(String(parts[1])),
                  let values = try? file.resourceValues(forKeys: fields), values.isRegularFile == true else { continue }
            let date = values.contentModificationDate ?? .distantPast
            // Interrupted older refreshes can leave two files. Use the newest saved picture.
            if index.held[key] == nil || date > (index.saved[key] ?? .distantPast) {
                index.held[key] = String(parts[1]); index.saved[key] = date
            }
        }
        return index
    }

    func close() {
        generation += 1; revision += 1
        indexing?.task.cancel(); asking?.task.cancel(); retrying?.cancel()
        for work in reading.values { work.task.cancel() }
        for work in loading.values { work.task.cancel() }
        indexing = nil; asking = nil; retrying = nil; reading = [:]; loading = [:]
        for watch in watches.values { watch.picture?.show(nil) }
        watches = watches.filter { $0.value.picture != nil }; recent = [:]; access = 0
        images = [:]; held = [:]; saved = [:]; folder = nil
        wanted = [:]; expected = [:]; pending = [:]; failed = [:]; session = nil
    }

    nonisolated private static func name(_ key: String) -> String { key.replacingOccurrences(of: ":", with: "_") }
    nonisolated private static func key(_ name: String) -> String? {
        let key = name.replacingOccurrences(of: "_", with: ":")
        return validKey(key) ? key : nil
    }

    nonisolated private static func validKey(_ key: String) -> Bool {
        let id = key.hasPrefix("c:") ? String(key.dropFirst(2)) : key
        return !id.isEmpty && id.utf8.allSatisfy { $0 >= 48 && $0 <= 57 } && (Int64(id) ?? 0) > 0
    }

    nonisolated private static func version(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.allSatisfy { $0 >= 48 && $0 <= 57 } && (Int64(value) ?? 0) > 0
    }

    private func file(_ key: String, _ version: String) -> URL? { folder?.appendingPathComponent(Self.name(key) + "." + version) }

    /// Someone's picture is on screen. `key` is a chat, or `c:` and a person.
    func want(_ key: String) {
        guard Self.validKey(key), folder != nil else { return }
        wanted[key, default: 0] += 1
        touch(key)
        read(key)
        if session != model?.session { changed() } else if wanted[key] == 1 { schedule() }
    }

    /// Several visible views can share a picture. Only the last one releases its work.
    func unwant(_ key: String) {
        guard let count = wanted[key] else { return }
        if count > 1 { wanted[key] = count - 1; return }
        wanted[key] = nil; expected[key] = nil; pending[key] = nil
        reading[key]?.task.cancel(); reading[key] = nil
        loading[key]?.task.cancel()
        trim()
        if wanted.isEmpty { asking?.task.cancel(); asking = nil; retrying?.cancel(); retrying = nil }
    }

    private func current(_ mine: Int, _ account: Int, _ model: Model) -> Bool {
        mine == generation && folder != nil && self.model === model && model.isCurrentAccount(account) && !Task.isCancelled
    }

    private func read(_ key: String) {
        guard indexing == nil, images[key] == nil, reading[key] == nil, let model, let version = held[key], let file = file(key, version) else { return }
        let mine = generation, account = model.accountGeneration, token = UUID()
        let task = Task { [weak self] in
            guard let self else { return }
            defer { if reading[key]?.token == token { reading[key] = nil } }
            let image = await Pictures.load(file, edge: 240)
            guard current(mine, account, model), wanted[key] != nil, held[key] == version else { return }
            if let image { if images[key] == nil { show(image, for: key) } }
            else {
                // A corrupt file is a cache miss, not a reason to skip the same version forever.
                held[key] = nil; saved[key] = nil
                try? FileManager.default.removeItem(at: file)
                schedule()
            }
        }
        reading[key] = Work(token: token, task: task)
    }

    /// Fresh appearance, connection or Data saver state. Saved pictures stay while work is renewed.
    func changed() {
        revision += 1
        session = model?.session
        failed = [:]; expected = [:]; pending = [:]
        for work in loading.values { work.task.cancel() }
        retrying?.cancel(); retrying = nil
        schedule()
    }

    /// Coalesce the visible keys, keeping the bridge question and download queue bounded.
    private func schedule() {
        asking?.task.cancel()
        guard !wanted.isEmpty, folder != nil else { asking = nil; return }
        let token = UUID()
        let task = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 120_000_000)
            guard let self, !Task.isCancelled else { return }
            await look()
            if asking?.token == token { asking = nil; retry() }
        }
        asking = Work(token: token, task: task)
    }

    private func look() async {
        if let work = indexing { await work.task.value }
        guard let model, !model.sparing, let session = model.session, !wanted.isEmpty else { return }
        let mine = generation, account = model.accountGeneration, revision = revision, keys = wanted.keys.sorted()
        for start in stride(from: 0, to: keys.count, by: Self.batchSize) {
            guard current(mine, account, model), model.session == session, self.revision == revision, !model.sparing else { return }
            let batch = Array(keys[start..<min(start + Self.batchSize, keys.count)]).filter { wanted[$0] != nil }
            guard !batch.isEmpty else { continue }
            guard let versions = (try? await model.ask("picture_versions", ["keys": batch]))?.row("versions"),
                  current(mine, account, model), model.session == session, self.revision == revision, !model.sparing else { return }
            for key in batch where wanted[key] != nil {
                // Omission means the session has no link yet, including during an offline start.
                // It does not establish that a previously saved picture was deleted.
                guard let version = versions[key] as? String, Self.version(version) else {
                    expected[key] = nil; pending[key] = nil; continue
                }
                expected[key] = version
                if held[key] == version, images[key] != nil, !stale(key) { continue }
                if !mayTry(key, version) { continue }
                pending[key] = version
            }
            pump()
        }
    }

    private func stale(_ key: String) -> Bool {
        guard let date = saved[key] else { return true }
        let age = now().timeIntervalSince(date)
        return age < 0 || age >= Self.lifetime
    }

    private func mayTry(_ key: String, _ version: String) -> Bool {
        guard let miss = failed[key], miss.version == version else { return true }
        let age = now().timeIntervalSince(miss.at)
        return age < 0 || age >= 60
    }

    private func pump() {
        guard let model, !model.sparing, model.online, let session = model.session else { return }
        for key in pending.keys.sorted() where loading[key] == nil {
            guard loading.count < Self.downloads else { break }
            guard let version = pending.removeValue(forKey: key), wanted[key] != nil, mayTry(key, version) else { continue }
            let mine = generation, account = model.accountGeneration, revision = revision, token = UUID()
            let task = Task { [weak self] in
                guard let self else { return }
                defer {
                    if loading[key]?.token == token { loading[key] = nil; pump() }
                }
                await fetch(key, version, model, mine: mine, account: account, session: session, revision: revision)
            }
            loading[key] = Work(token: token, task: task)
        }
    }

    private func fetch(_ key: String, _ version: String, _ model: Model, mine: Int, account: Int, session: Int, revision: Int) async {
        func valid() -> Bool {
            current(mine, account, model) && model.session == session && self.revision == revision
                && wanted[key] != nil && expected[key] == version && !model.sparing && model.online
        }
        if let work = reading[key] { await work.task.value }
        guard valid(), let folder, let to = file(key, version) else { return }
        if held[key] == version, images[key] != nil, !stale(key) { return }
        // The bridge cannot cancel a synchronous CDN request. A unique staging file prevents a
        // late answer from overwriting a newer version or recreating a usable cache after close.
        let temporary = folder.appendingPathComponent(UUID().uuidString + ".download")
        defer { try? FileManager.default.removeItem(at: temporary) }
        do {
            _ = try await model.ask("picture", ["key": key, "to": temporary.path], slow: true)
            guard valid() else { return }
            guard let image = await Pictures.load(temporary, edge: 240) else { throw Engine.Refused(code: "image") }
            guard valid() else { return }
            // The link may have changed between the first lookup and the download starting.
            let versions = try await model.ask("picture_versions", ["keys": [key]])
            guard valid() else { return }
            guard versions.row("versions")?[key] as? String == version else { schedule(); return }
            let date = now()
            await Task.detached(priority: .utility) {
                try? FileManager.default.setAttributes([.modificationDate: date], ofItemAtPath: temporary.path)
            }.value
            guard valid() else { return }
            // The bridge already wrote the bytes. An atomic rename avoids reading and rewriting
            // the whole file here. Keep this last metadata operation beside the account check,
            // with no suspension that could install a retired account's download after close.
            guard rename(temporary.path, to.path) == 0 else { throw CocoaError(.fileWriteUnknown) }
            let old = held[key]
            held[key] = version; saved[key] = date; show(image, for: key); failed[key] = nil
            if let old, old != version, let file = file(key, old) { try? FileManager.default.removeItem(at: file) }
        } catch {
            if valid() { failed[key] = Miss(version: version, at: now()) }
        }
    }

    /// A missing initial link or a transient failure must recover without requiring a new row.
    private func retry() {
        retrying?.cancel()
        guard !wanted.isEmpty, model?.session != nil, model?.sparing == false else { retrying = nil; return }
        retrying = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 60_000_000_000)
            if !Task.isCancelled { self?.schedule() }
        }
    }

    nonisolated static func initials(_ name: String) -> String {
        name.split(whereSeparator: { $0.isWhitespace }).prefix(2).compactMap(\.first).map(String.init).joined().uppercased()
    }
}

/// Reading pictures from files, away from the screen's thread.
enum Pictures {
    static func load(_ file: URL, edge: Int) async -> UIImage? {
        await Task.detached(priority: .userInitiated) { small(CGImageSourceCreateWithURL(file as CFURL, nil), edge) }.value
    }

    static func load(_ data: Data, edge: Int) async -> UIImage? {
        await Task.detached(priority: .userInitiated) { small(CGImageSourceCreateWithData(data as CFData, nil), edge) }.value
    }

    static func small(_ source: CGImageSource?, _ edge: Int) -> UIImage? {
        guard let source else { return nil }
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: edge]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary).map { UIImage(cgImage: $0) }
    }

    /// The pictures of a moving GIF or WebP, or nil for a still one.
    static func moving(_ file: URL, edge: Int) async -> UIImage? {
        await Task.detached(priority: .userInitiated) { () -> UIImage? in
            guard let source = CGImageSourceCreateWithURL(file as CFURL, nil) else { return nil }
            let count = min(CGImageSourceGetCount(source), 200)
            guard count > 1 else { return nil }
            let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: edge,
                kCGImageSourceShouldCacheImmediately: true]
            var frames: [UIImage] = [], seconds = 0.0
            for at in 0..<count {
                guard let frame = CGImageSourceCreateThumbnailAtIndex(source, at, options as CFDictionary) else { continue }
                frames.append(UIImage(cgImage: frame))
                let all = CGImageSourceCopyPropertiesAtIndex(source, at, nil) as? [CFString: Any]
                let gif = all?[kCGImagePropertyGIFDictionary] as? [CFString: Any], webp = all?[kCGImagePropertyWebPDictionary] as? [CFString: Any]
                let delay = gif?[kCGImagePropertyGIFUnclampedDelayTime] as? Double ?? webp?[kCGImagePropertyWebPUnclampedDelayTime] as? Double ?? 0.1
                seconds += delay < 0.02 ? 0.1 : delay
            }
            return frames.count > 1 ? UIImage.animatedImage(with: frames, duration: seconds) : nil
        }.value
    }
}

/// A picture that may move.
struct Moving: UIViewRepresentable {
    let image: UIImage
    var fit = UIView.ContentMode.scaleAspectFit

    func makeUIView(context: Context) -> UIImageView {
        let view = UIImageView()
        view.clipsToBounds = true
        for axis in [NSLayoutConstraint.Axis.horizontal, .vertical] {
            view.setContentHuggingPriority(.defaultLow, for: axis)
            view.setContentCompressionResistancePriority(.defaultLow, for: axis)
        }
        return view
    }

    func updateUIView(_ view: UIImageView, context: Context) {
        view.contentMode = fit
        if view.image !== image { view.image = image }
    }
}

/// Someone's picture, or their initials until there is one.
struct Face: View {
    @EnvironmentObject private var faces: Faces
    @State private var showing: String?
    @State private var owner: Faces?
    let key: String
    let name: String
    var size = 52.0
    /// Whose activity the dot shows; nil for none.
    var dot: String?
    private var group = false

    init(chat: String, name: String, size: Double = 52, dot: Bool = false, group: Bool = false) {
        (key, self.name, self.size, self.dot) = (chat, name, size, dot ? chat : nil)
        self.group = group
    }

    init(person: String, name: String, size: Double = 52, dot: Bool = false) {
        // The bridge resolves a person's contact and one-to-one chat pictures together.
        (key, self.name, self.size, self.dot) = ("c:" + person, name, size, dot ? person : nil)
    }

    var body: some View {
        FacePortrait(picture: faces.picture(key), name: name, size: size, group: group)
            .overlay(alignment: .bottomTrailing) {
                if let dot { FacePresence(person: dot, size: size) }
            }
            .onAppear { watch() }
            .onChange(of: key) { _ in watch() }
            .onChange(of: ObjectIdentifier(faces)) { _ in watch() }
            .onDisappear {
                if let showing { owner?.unwant(showing) }
                showing = nil; owner = nil
            }
            .accessibilityHidden(true)
    }

    private func watch() {
        guard owner !== faces || showing != key else { return }
        if let showing { owner?.unwant(showing) }
        owner = faces; showing = key; faces.want(key)
    }
}

/// Image changes invalidate just the portrait for this key.
private struct FacePortrait: View {
    @ObservedObject var picture: Faces.Picture
    let name: String
    let size: Double
    let group: Bool

    var body: some View {
        Group {
            if let image = picture.image {
                Image(uiImage: image).resizable().scaledToFill().frame(width: size, height: size).clipShape(Circle())
            } else {
                Group {
                    if initials.isEmpty { Image(systemName: group ? "person.2.fill" : "person.fill") }
                    else { Text(initials) }
                }
                .font(.system(size: size * 0.36, weight: .semibold)).foregroundStyle(.white)
                .frame(width: size, height: size).background(tint, in: Circle())
            }
        }
    }

    private var initials: String { Faces.initials(name) }

    /// From the name, so that a person and the chat with them look alike. The letters are stirred well (FNV-1a).
    private var tint: Color {
        let hash = name.utf8.reduce(UInt64(0xcbf29ce484222325)) { ($0 ^ UInt64($1)) &* 0x100000001b3 }
        let mixed = (hash ^ hash >> 29) &* 0xbf58476d1ce4e5b9
        return Color(hue: Double((mixed ^ mixed >> 32) % 360) / 360, saturation: 0.55, brightness: 0.62)
    }
}

/// Only avatars requesting a dot subscribe to the model's presence changes.
private struct FacePresence: View {
    @EnvironmentObject private var model: Model
    let person: String
    let size: Double

    var body: some View {
        if model.isActive(person) {
            Circle().fill(Color(red: 0.19, green: 0.75, blue: 0.29)).frame(width: size * 0.27, height: size * 0.27)
                .overlay(Circle().strokeBorder(Color(.systemBackground), lineWidth: 2).padding(-2))
        }
    }
}
