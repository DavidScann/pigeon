import AVFoundation
import SwiftUI
import UniformTypeIdentifiers

/// The pictures, sounds and files of messages: fetched when they come into view or are asked for, and
/// kept in the account's folder up to a limit.
@MainActor final class Media: ObservableObject {
    struct Part: Equatable { let token: Int; let kind: Kind; let name: String }
    struct Facts: Equatable {
        let encrypted, gif: Bool
        let size: Int, seconds: Double, bars: [Int], parts: [Part]
        var name: String { parts.first?.name ?? "" }
    }

    weak var model: Model?
    /// Moves when the links of older pictures may work again.
    @Published private(set) var version = 0
    /// Updating one download must not invalidate every tile, voice player and file card.
    @MainActor final class Meter: ObservableObject {
        @Published fileprivate(set) var fraction: Double?
        init(_ value: Double?) { fraction = value }
    }
    private struct Observer { weak var meter: Meter? }
    private var observers: [String: Observer] = [:]
    private var progress: [String: Double] = [:]

    func meter(for message: Message) -> Meter {
        let key = Self.key(message)
        if let existing = observers[key]?.meter { return existing }
        if observers.count >= 128 { observers = observers.filter { $0.value.meter != nil } }
        let meter = Meter(progress[key])
        observers[key] = Observer(meter: meter)
        return meter
    }

    private func update(_ key: String, _ fraction: Double?) {
        guard progress[key] != fraction else { return }
        progress[key] = fraction
        observers[key]?.meter?.fraction = fraction
    }

    private let images = NSCache<NSString, UIImage>()
    private var known: [String: Facts] = [:]
    private var running: [String: Task<URL?, Never>] = [:]
    private var transfers: [String: Int] = [:]
    private var folder: URL?
    private var busy = 0, line: [CheckedContinuation<Void, Never>] = []

    func open(_ account: URL) {
        images.totalCostLimit = 160_000_000
        let folder = account.appendingPathComponent("media", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        self.folder = folder
        Task.detached(priority: .background) { Self.tidy(folder) }
    }

    func close() {
        images.removeAllObjects()
        running.values.forEach { $0.cancel() }
        for observer in observers.values { observer.meter?.fraction = nil }
        observers = [:]
        (known, running, transfers, progress, folder) = ([:], [:], [:], [:], nil)
    }

    func changed() { version += 1 }

    /// The files not looked at for longest go first.
    private nonisolated static func tidy(_ folder: URL) {
        let keys: Set<URLResourceKey> = [.contentAccessDateKey, .totalFileAllocatedSizeKey, .isRegularFileKey]
        guard let all = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: Array(keys)) else { return }
        var files: [(url: URL, date: Date, size: Int)] = []
        for case let url as URL in all {
            guard let values = try? url.resourceValues(forKeys: keys), values.isRegularFile == true else { continue }
            files.append((url, values.contentAccessDate ?? .distantPast, values.totalFileAllocatedSize ?? 0))
        }
        var total = files.reduce(0) { $0 + $1.size }
        for file in files.sorted(by: { $0.date < $1.date }) where total > 400_000_000 {
            try? FileManager.default.removeItem(at: file.url)
            total -= file.size
        }
    }

    static func key(_ message: Message, _ token: Int = 0) -> String { message.id + "/\(token)" }

    /// A folder of its own for each file, so that it can keep its name.
    private func home(_ key: String) -> URL? {
        let hash = key.utf8.reduce(UInt64(0xcbf29ce484222325)) { ($0 ^ UInt64($1)) &* 0x100000001b3 }
        return folder?.appendingPathComponent(String(hash, radix: 36), isDirectory: true)
    }

    // MARK: Facts

    func forgetFacts(_ message: Message) { known[message.id] = nil }

    func facts(_ message: Message) async -> Facts? {
        if let found = known[message.id] { return found }
        #if DEMO
        if model?.demo == true { return Demo.facts(message) }
        #endif
        guard let model, let row = try? await model.ask("parts", ["message": message.id], in: message.thread) else { return nil }
        let facts = Facts(encrypted: row.flag("encrypted"), gif: row.flag("gif"), size: row.number("size"), seconds: row["seconds"] as? Double ?? 0,
            bars: row["bars"] as? [Int] ?? [],
            parts: row.rows("parts").map { Part(token: $0.number("token"), kind: Kind(rawValue: $0.text("kind")) ?? .other, name: $0.text("name")) })
        // A plain file's links can come later.
        if facts.encrypted || !facts.parts.isEmpty { known[message.id] = facts }
        return facts
    }

    // MARK: Stills

    func cached(_ message: Message, _ token: Int = 0, sharp: Bool = false) -> UIImage? {
        images.object(forKey: (Self.key(message, token) + (sharp ? "#" : "")) as NSString) ?? (sharp ? nil : images.object(forKey: (Self.key(message, token) + "#") as NSString))
    }

    private func keep(_ image: UIImage, _ key: String) {
        images.setObject(image, forKey: key as NSString, cost: Int(image.size.width * image.scale * image.size.height * image.scale) * 4 * max(1, image.images?.count ?? 1))
    }

    /// The small picture that stands for a photo, video or sticker. `token` is 0 for the first one.
    func still(_ message: Message, _ token: Int = 0, automatic: Bool = true) async -> UIImage? {
        if let found = cached(message, token) { return found }
        #if DEMO
        if model?.demo == true { let image = Demo.picture(message); keep(image, Self.key(message, token)); return image }
        #endif
        let key = Self.key(message, token)
        guard let model, let home = home(key) else { return nil }
        let file = home.appendingPathComponent("still")
        if !FileManager.default.fileExists(atPath: file.path) {
            try? FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
            guard let real = await real(message, token), !Task.isCancelled, model.media === self else { return nil }
            let local = automatic && model.sparing
            guard (try? await model.ask("preview", ["message": message.id, "token": real, "to": file.path,
                "local_only": local], in: message.thread, slow: !local)) != nil else { return nil }
        }
        guard let image = await Pictures.load(file, edge: 1000) else { try? FileManager.default.removeItem(at: file); return nil }
        keep(image, key)
        return image
    }

    /// The photo or sticker itself, no larger than a bubble needs. It may move.
    func sharp(_ message: Message, _ token: Int = 0, automatic: Bool = true) async -> UIImage? {
        if let found = cached(message, token, sharp: true) { return found }
        #if DEMO
        if model?.demo == true { return nil }
        #endif
        guard let file = await file(message, token, quiet: true, automatic: automatic) else { return nil }
        var image: UIImage?
        if message.kind == .sticker || message.kind == .gif || file.pathExtension == "gif" { image = await Pictures.moving(file, edge: 480) }
        if image == nil { image = await Pictures.load(file, edge: 1200) }
        guard let image else { return nil }
        keep(image, Self.key(message, token) + "#")
        return image
    }

    /// Encrypted files have the number 0. Plain ones are numbered by their links.
    private func real(_ message: Message, _ token: Int) async -> Int? {
        guard token == 0 else { return token }
        guard let facts = await facts(message) else { return nil }
        return facts.encrypted ? 0 : facts.parts.first?.token
    }

    // MARK: Files

    /// The file when it is already here.
    func here(_ message: Message, _ token: Int = 0) -> URL? {
        guard let home = home(Self.key(message, token)), let names = try? FileManager.default.contentsOfDirectory(atPath: home.path),
              let name = names.first(where: { $0 != "still" && !$0.hasPrefix(".") }) else { return nil }
        return home.appendingPathComponent(name)
    }

    /// Fetches the file once, however many ask. `quiet` says nothing when it fails.
    func file(_ message: Message, _ token: Int = 0, quiet: Bool = false, reload: Bool = false, automatic: Bool = false) async -> URL? {
        if !reload, let found = here(message, token) { return found }
        guard !Task.isCancelled, !automatic || model?.sparing == false else { return nil }
        let key = Self.key(message, token)
        if let task = running[key] { return await task.value }
        if reload { known[message.id] = nil }
        let task = Task { () -> URL? in
            await enter()
            defer { leave() }
            guard !Task.isCancelled, !automatic || model?.sparing == false else { return nil }
            return await fetch(message, token, key, quiet, automatic)
        }
        running[key] = task
        let found = await task.value
        running[key] = nil
        update(key, nil)
        return found
    }

    func cancel(_ message: Message, _ token: Int = 0) {
        let key = Self.key(message, token)
        running[key]?.cancel()
        if let transfer = transfers[key] { Task { _ = try? await model?.ask("cancel_transfer", ["transfer": transfer]) } }
    }

    private func enter() async {
        if busy < 4 { busy += 1 } else { await withCheckedContinuation { line.append($0) } }
    }

    private func leave() { if line.isEmpty { busy -= 1 } else { line.removeFirst().resume() } }

    private nonisolated static func availableRoom(_ folder: URL) async -> Int {
        let capacity = (try? folder.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]).volumeAvailableCapacityForImportantUsage) ?? 200_000_000
        return Int(max(0, capacity - 64_000_000))
    }

    private func fetch(_ message: Message, _ token: Int, _ key: String, _ quiet: Bool, _ automatic: Bool) async -> URL? {
        guard let model, let folder, let home = home(key), let real = await real(message, token) else {
            if !quiet { Toast.say("This file isn’t available right now.") }
            return nil
        }
        let room = await Self.availableRoom(folder)
        guard !Task.isCancelled, model.media === self, !automatic || !model.sparing,
              let transfer = (try? await model.ask("begin_transfer"))?.number("transfer") else { return nil }
        guard model.media === self, !automatic || !model.sparing else {
            _ = try? await model.ask("end_transfer", ["transfer": transfer])
            return nil
        }
        transfers[key] = transfer
        let watch = Task {
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 300_000_000) } catch { return }
                guard let row = try? await model.ask("transfer_progress", ["transfer": transfer]), row.number("total") > 1_000_000 else { continue }
                guard !Task.isCancelled, transfers[key] == transfer else { return }
                update(key, min(1, max(0, Double(row.number("done")) / Double(row.number("total")))))
            }
        }
        let staged = folder.appendingPathComponent(".to-" + UUID().uuidString)
        let answer = try? await model.ask("fetch", ["message": message.id, "token": real, "transfer": transfer, "directory": folder.path,
            "room": room, "to": staged.path], in: message.thread, slow: true)
        watch.cancel()
        transfers[key] = nil
        let why = (try? await model.ask("end_transfer", ["transfer": transfer]))?.number("why") ?? 0
        guard answer != nil else {
            if !quiet && why != 1 { Toast.say(why == 2 ? "This file is too large." : why == 3 ? "There isn’t enough room on this device." : "Couldn’t load this file.") }
            return nil
        }
        let facts = await facts(message)
        let said = facts?.parts.first { $0.token == real }?.name ?? facts?.name ?? ""
        let file = home.appendingPathComponent(FileType.name(said, of: message.kind, at: staged))
        try? FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        try? FileManager.default.removeItem(at: file)
        do { try FileManager.default.moveItem(at: staged, to: file) } catch { try? FileManager.default.removeItem(at: staged); return nil }
        return file
    }
}

struct DownloadProgress<Content: View>: View {
    @ObservedObject var meter: Media.Meter
    @ViewBuilder let content: (Double?) -> Content
    var body: some View { content(meter.fraction) }
}

extension Media {
    /// Re-read Android's eligibility rule before each automatic export, never trusting cached chat info.
    func autoSaveAllowed(_ message: Message, since: UInt64) async -> Bool {
        guard let model, let owner = model.account else { return false }
        let generation = model.accountGeneration
        @MainActor func current() -> Bool {
            !Task.isCancelled && model.account == owner && model.isCurrentAccount(generation) && model.media === self
                && Choice.photoSaveStart == since && !model.demo && !model.hidden && UIApplication.shared.isProtectedDataAvailable
                && (!Choice.on(Choice.lock) || UIApplication.shared.applicationState == .active)
        }
        guard current() else { return false }
        let answer = try? await model.ask("photo_savable", ["message": message.id, "since_ms": since], in: message.thread)
        return current() && answer?.flag("savable") == true
    }
}

/// What a file is, by its first bytes, and a fitting name.
enum FileType {
    static func ending(_ file: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: file), let head = try? handle.read(upToCount: 16), head.count >= 12 else { return nil }
        try? handle.close()
        let bytes = [UInt8](head)
        func has(_ text: String, _ at: Int) -> Bool { bytes.count >= at + text.utf8.count && Array(bytes[at..<at + text.utf8.count]) == Array(text.utf8) }
        if bytes[0] == 0xff && bytes[1] == 0xd8 { return "jpg" }
        if bytes[0] == 0x89 && has("PNG", 1) { return "png" }
        if has("GIF8", 0) { return "gif" }
        if has("RIFF", 0) && has("WEBP", 8) { return "webp" }
        if has("caff", 0) { return "caf" }
        if has("OggS", 0) { return "ogg" }
        if has("%PDF", 0) { return "pdf" }
        if has("ftyp", 4) { return has("M4A", 8) ? "m4a" : has("heic", 8) || has("mif1", 8) ? "heic" : has("qt", 8) ? "mov" : "mp4" }
        return nil
    }

    static func name(_ said: String, of kind: Kind, at file: URL) -> String {
        let found = ending(file)
        var clean = said.components(separatedBy: CharacterSet(charactersIn: "/\\:\0").union(.controlCharacters)).joined(separator: "_")
        while clean.hasPrefix(".") { clean.removeFirst() }
        clean = String(clean.suffix(120))
        if kind == .document && !clean.isEmpty { return clean }
        let base = clean.isEmpty ? kind.words : (clean as NSString).deletingPathExtension
        let ending: String
        switch kind {
        case .voice, .audio: ending = found == "mp4" ? "m4a" : found ?? "m4a"
        case .video, .gif: ending = found ?? "mp4"
        case .image, .camera: ending = found ?? "jpg"
        case .sticker: ending = found ?? "webp"
        default: ending = found ?? (clean as NSString).pathExtension
        }
        return (base.isEmpty ? "File" : base) + (ending.isEmpty ? "" : "." + ending)
    }

    static func mime(_ file: URL) -> String { UTType(filenameExtension: file.pathExtension)?.preferredMIMEType ?? "application/octet-stream" }
}

/// Makes files ready to be sent: no larger than a chat takes, in a form every Messenger shows, and
/// without where and when a photo was taken.
enum Maker {
    struct Trouble: Error { let words: String }

    static let plainMost = 25_000_000, sealedMost = 100_000_000

    static func photo(_ source: CGImageSource?, to file: URL, hd: Bool) async throws -> OutFile {
        let made = await Task.detached(priority: .userInitiated) { () -> OutFile? in
            if hd {
                guard let made = HDPhotoImageIO.prepare(source), (try? made.data.write(to: file, options: .atomic)) != nil else { return nil }
                let image = UIImage(cgImage: made.picture.image)
                return OutFile(path: file.path, name: "Photo.jpg", mime: "image/jpeg", width: made.picture.width, height: made.picture.height,
                               thumbnail: thumbnail(image, beside: file))
            }
            guard let image = Pictures.small(source, 2048), let cg = image.cgImage else { return nil }
            var quality = 0.85
            var data = flat(image).jpegData(compressionQuality: quality)
            while let size = data?.count, size > 8_000_000, quality > 0.4 { quality -= 0.15; data = flat(image).jpegData(compressionQuality: quality) }
            guard let data, !data.isEmpty, data.count <= HDPhotoPreparation.mostBytes, (try? data.write(to: file, options: .atomic)) != nil else { return nil }
            return OutFile(path: file.path, name: "Photo.jpg", mime: "image/jpeg", width: cg.width, height: cg.height, thumbnail: thumbnail(image, beside: file))
        }.value
        guard let made else { throw Trouble(words: "This photo can’t be read.") }
        return made
    }

    /// Without transparency, which a JPEG would turn black.
    private static func flat(_ image: UIImage) -> UIImage {
        let format = UIGraphicsImageRendererFormat()
        (format.scale, format.opaque) = (1, true)
        return UIGraphicsImageRenderer(size: image.size, format: format).image { context in
            UIColor.white.setFill()
            context.fill(CGRect(origin: .zero, size: image.size))
            image.draw(at: .zero)
        }
    }

    /// A small picture of at most 32 KB that is sent along, so that something shows at once.
    static func thumbnail(_ image: UIImage, beside file: URL) -> String? {
        let scale = min(1, 320 / max(image.size.width, image.size.height))
        let size = CGSize(width: max(1, (image.size.width * scale).rounded()), height: max(1, (image.size.height * scale).rounded()))
        let format = UIGraphicsImageRendererFormat()
        (format.scale, format.opaque) = (1, true)
        let small = UIGraphicsImageRenderer(size: size, format: format).image { _ in image.draw(in: CGRect(origin: .zero, size: size)) }
        for quality in [0.7, 0.5, 0.3, 0.15] {
            guard let data = small.jpegData(compressionQuality: quality), data.count <= 32_000 else { continue }
            let to = file.appendingPathExtension("small")
            return (try? data.write(to: to)) == nil ? nil : to.path
        }
        return nil
    }

    static func video(_ source: URL, to file: URL, most: Int) async throws -> OutFile {
        var owned = false, ownedThumbnail = false, ready = false
        var small: String?
        defer {
            if owned && !ready { try? FileManager.default.removeItem(at: file) }
            if ownedThumbnail && (!ready || small == nil) { try? FileManager.default.removeItem(at: file.appendingPathExtension("small")) }
        }
        do {
            try await VideoPreparationExport.prepare(source, to: file, most: most)
            owned = true
            try Task.checkCancellation()
            let facts = try await VideoPreparationExport.facts(file)
            guard let picture = facts.videos.first else { throw VideoPreparation.Failure.invalidOutput }
            let shown = picture.shown
            let still = await frame(file)
            try Task.checkCancellation()
            let smallFile = file.appendingPathExtension("small")
            let existingThumbnail = FileManager.default.fileExists(atPath: smallFile.path)
                || (try? FileManager.default.destinationOfSymbolicLink(atPath: smallFile.path)) != nil
            ownedThumbnail = !existingThumbnail && still != nil
            small = existingThumbnail ? nil : still.flatMap { thumbnail($0, beside: file) }
            try Task.checkCancellation()
            ready = true
            return OutFile(path: file.path, name: "Video.mp4", mime: "video/mp4", width: Int(shown.width.rounded()), height: Int(shown.height.rounded()),
                           thumbnail: small)
        } catch is CancellationError {
            throw CancellationError()
        } catch let failure as VideoPreparation.Failure {
            throw Trouble(words: failure.words)
        } catch {
            throw Trouble(words: VideoPreparation.Failure.encoding.words)
        }
    }

    static func frame(_ file: URL) async -> UIImage? {
        await Task.detached(priority: .userInitiated) { () -> UIImage? in
            let maker = AVAssetImageGenerator(asset: AVURLAsset(url: file))
            maker.appliesPreferredTrackTransform = true
            return (try? maker.copyCGImage(at: .zero, actualTime: nil)).map { UIImage(cgImage: $0) }
        }.value
    }

    /// Encrypted chats carry a GIF as a short silent video.
    static func gif(_ source: URL, to file: URL) async throws -> OutFile {
        guard let moving = await Pictures.moving(source, edge: 480), let frames = moving.images, let first = frames.first?.cgImage else {
            throw Trouble(words: "This GIF can’t be read.")
        }
        let width = max(2, first.width / 2 * 2), height = max(2, first.height / 2 * 2)
        try? FileManager.default.removeItem(at: file)
        let writer = try AVAssetWriter(outputURL: file, fileType: .mp4)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: width, AVVideoHeightKey: height])
        input.expectsMediaDataInRealTime = false
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height])
        writer.add(input)
        guard writer.startWriting() else { throw Trouble(words: "This GIF can’t be converted.") }
        writer.startSession(atSourceTime: .zero)
        let each = min(moving.duration, 20) / Double(frames.count)
        for (at, frame) in frames.enumerated() {
            guard let image = frame.cgImage, let pool = adaptor.pixelBufferPool else { continue }
            var made: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
            guard let buffer = made else { continue }
            CVPixelBufferLockBaseAddress(buffer, [])
            if let context = CGContext(data: CVPixelBufferGetBaseAddress(buffer), width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: CVPixelBufferGetBytesPerRow(buffer), space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue) {
                context.setFillColor(UIColor.white.cgColor)
                context.fill(CGRect(x: 0, y: 0, width: width, height: height))
                context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            }
            CVPixelBufferUnlockBaseAddress(buffer, [])
            for _ in 0..<200 where !input.isReadyForMoreMediaData { try? await Task.sleep(nanoseconds: 10_000_000) }
            adaptor.append(buffer, withPresentationTime: CMTime(seconds: Double(at) * each, preferredTimescale: 600))
        }
        input.markAsFinished()
        writer.endSession(atSourceTime: CMTime(seconds: Double(frames.count) * each, preferredTimescale: 600))
        await writer.finishWriting()
        guard writer.status == .completed else { throw Trouble(words: "This GIF can’t be converted.") }
        return OutFile(path: file.path, name: "Animation.mp4", mime: "video/mp4", width: width, height: height, thumbnail: thumbnail(UIImage(cgImage: first), beside: file), gif: true)
    }

    /// Any file as this chat takes it. `room` gives a new place in the outbox by its ending.
    @MainActor static func file(_ source: URL, encrypted: Bool, hd: Bool = false, asFile: Bool = false, room: (String) -> URL?) async throws -> OutFile {
        try Task.checkCancellation()
        guard let copy = room(source.pathExtension) else { throw Trouble(words: "This file can’t be read.") }
        let type = UTType(filenameExtension: source.pathExtension) ?? FileType.ending(source).flatMap { UTType(filenameExtension: $0) }
        let most = encrypted ? sealedMost : plainMost
        if !asFile, let type {
            if type.conforms(to: .gif) {
                if encrypted, let to = room("mp4") { return try await gif(source, to: to) }
            } else if type.conforms(to: .image), let to = room("jpg") {
                return try await photo(CGImageSourceCreateWithURL(source as CFURL, nil), to: to, hd: hd)
            } else if type.conforms(to: .movie), let to = room("mp4") {
                return try await video(source, to: to, most: most)
            } else if encrypted, type.conforms(to: .audio), let to = room("m4a"),
                      let shape = try await SoundNoteExport.prepare(source, to: to, most: most) {
                return OutFile(path: to.path, name: SoundNote.name(source.lastPathComponent), mime: "audio/mp4", shape: shape, voice: true)
            }
        }
        // Work only on this outbox copy. A cancellation or failed limit check must not leave a sendable
        // partial attachment; unsupported formats keep all their original bytes and the sheet's warning.
        var ready = false, ownsCopy = false
        defer { if ownsCopy && !ready { try? FileManager.default.removeItem(at: copy) } }
        do { try FileManager.default.copyItem(at: source, to: copy) } catch { throw Trouble(words: "This file can’t be read.") }
        ownsCopy = true
        let size = (try? FileManager.default.attributesOfItem(atPath: copy.path)[.size] as? Int) ?? 0
        guard size > 0 else { throw Trouble(words: "This file is empty.") }
        guard size <= most else { throw Trouble(words: "This file is too large. This chat takes files up to \(Words.size(most)).") }
        _ = try await FilePrivacy.clean(copy, most: most)
        try Task.checkCancellation()
        let finalSize = (try? FileManager.default.attributesOfItem(atPath: copy.path)[.size] as? Int) ?? 0
        guard finalSize > 0, finalSize <= most else { throw Trouble(words: "This file can’t be read.") }
        // As a file it must not turn into a picture, and an encrypted chat takes sounds only as voice messages.
        let shown = type.map { $0.conforms(to: .image) || $0.conforms(to: .movie) || $0.conforms(to: .audio) && encrypted } ?? false
        var mime = shown ? "application/octet-stream" : type?.preferredMIMEType ?? "application/octet-stream"
        if !asFile && type?.conforms(to: .gif) == true && !encrypted { mime = "image/gif" }
        ready = true
        return OutFile(path: copy.path, name: String(source.lastPathComponent.suffix(200)), mime: mime)
    }
}
