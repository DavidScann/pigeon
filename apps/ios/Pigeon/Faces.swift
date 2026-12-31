import ImageIO
import SwiftUI

/// Profile and group pictures. Each stays in memory while the app runs and on disk after that, and the
/// one shown stays until its successor is there, so none ever blinks.
@MainActor final class Faces: ObservableObject {
    weak var model: Model?
    @Published private(set) var images: [String: UIImage] = [:]
    /// The version on disk by key, as in the file names.
    private var held: [String: String] = [:]
    private var folder: URL?
    private var wanted = Set<String>(), loading = Set<String>(), failed: [String: Date] = [:]
    private var asking: Task<Void, Never>?

    func open(_ account: URL) {
        let folder = account.appendingPathComponent("faces", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        self.folder = folder
        for file in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [] {
            let parts = file.split(separator: ".")
            if parts.count == 2 { held[Self.key(String(parts[0]))] = String(parts[1]) }
        }
    }

    func close() {
        asking?.cancel()
        (images, held, folder, wanted, loading, failed) = ([:], [:], nil, [], [], [:])
    }

    private static func name(_ key: String) -> String { key.replacingOccurrences(of: ":", with: "_") }
    private static func key(_ name: String) -> String { name.replacingOccurrences(of: "_", with: ":") }

    private func file(_ key: String, _ version: String) -> URL? { folder?.appendingPathComponent(Self.name(key) + "." + version) }

    /// Someone's picture is on screen. `key` is a chat, or `c:` and a person.
    func want(_ key: String) {
        guard wanted.insert(key).inserted else { return }
        if images[key] == nil, let version = held[key], let file = file(key, version) {
            Task { if let image = await Pictures.load(file, edge: 240) { images[key] = images[key] ?? image } }
        }
        changed()
    }

    /// Asks which pictures are new, once for all that came into view together.
    func changed() {
        asking?.cancel()
        asking = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 120_000_000)
            if !Task.isCancelled { await self?.look() }
        }
    }

    private func look() async {
        guard let model, !model.sparing, model.session != nil, !wanted.isEmpty,
              let versions = (try? await model.ask("picture_versions", ["keys": Array(wanted)]))?.row("versions") else { return }
        guard !Task.isCancelled, !model.sparing else { return }
        for (key, value) in versions {
            guard let version = value as? String, version != held[key] || images[key] == nil, !loading.contains(key),
                  (failed[key + version] ?? .distantPast) < Date().addingTimeInterval(-60) else { continue }
            loading.insert(key)
            Task {
                await fetch(key, version)
                loading.remove(key)
            }
        }
    }

    private func fetch(_ key: String, _ version: String) async {
        guard let model, !model.sparing, let to = file(key, version) else { return }
        if version != held[key] || !FileManager.default.fileExists(atPath: to.path) {
            guard (try? await model.ask("picture", ["key": key, "to": to.path], slow: true)) != nil else { failed[key + version] = Date(); return }
        }
        guard let image = await Pictures.load(to, edge: 240) else { failed[key + version] = Date(); return }
        images[key] = image
        if let old = held[key], old != version, let file = file(key, old) { try? FileManager.default.removeItem(at: file) }
        held[key] = version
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
    @EnvironmentObject private var model: Model
    /// The first of these with a picture is shown.
    let keys: [String]
    let name: String
    var size = 52.0
    /// Whose activity the dot shows; nil for none.
    var dot: String?

    init(chat: String, name: String, size: Double = 52, dot: Bool = false) {
        (keys, self.name, self.size, self.dot) = ([chat], name, size, dot ? chat : nil)
    }

    init(person: String, name: String, size: Double = 52, dot: Bool = false) {
        (keys, self.name, self.size, self.dot) = (["c:" + person, person], name, size, dot ? person : nil)
    }

    var body: some View {
        Group {
            if let image = keys.lazy.compactMap({ faces.images[$0] }).first {
                Image(uiImage: image).resizable().scaledToFill().frame(width: size, height: size).clipShape(Circle())
            } else {
                Text(initials).font(.system(size: size * 0.36, weight: .semibold)).foregroundStyle(.white)
                    .frame(width: size, height: size).background(tint, in: Circle())
            }
        }
        .overlay(alignment: .bottomTrailing) {
            if let dot, model.isActive(dot) {
                Circle().fill(Color(red: 0.19, green: 0.75, blue: 0.29)).frame(width: size * 0.27, height: size * 0.27)
                    .overlay(Circle().strokeBorder(Color(.systemBackground), lineWidth: 2).padding(-2))
            }
        }
        .onAppear { keys.forEach(faces.want) }
        .accessibilityHidden(true)
    }

    private var initials: String { name.split(separator: " ").prefix(2).compactMap(\.first).map(String.init).joined().uppercased() }

    /// From the name, so that a person and the chat with them look alike. The letters are stirred well (FNV-1a).
    private var tint: Color {
        let hash = name.utf8.reduce(UInt64(0xcbf29ce484222325)) { ($0 ^ UInt64($1)) &* 0x100000001b3 }
        let mixed = (hash ^ hash >> 29) &* 0xbf58476d1ce4e5b9
        return Color(hue: Double((mixed ^ mixed >> 32) % 360) / 360, saturation: 0.55, brightness: 0.62)
    }
}
