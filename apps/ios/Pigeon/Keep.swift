import SwiftUI

/// What only this device knows about the chats: drafts, mutes, colors. One protected file beside the inbox.
@MainActor final class Keep: ObservableObject {
    struct Draft: Codable, Equatable {
        var text = ""
        var mentions: [Mention] = []
        var reply: String?
    }

    /// Someone named in a text. Places count UTF-16 units, as Messenger does.
    struct Mention: Codable, Equatable { var person: String; var at: Int; var length: Int }

    struct Saved: Codable, Equatable {
        /// Set only once the account's PIN prompt has actually appeared.
        var offeredRestore: Bool?
        var drafts: [String: Draft]? = [:]
        /// Until when, as Unix seconds; -1 until turned off.
        var muted: [String: Double]? = [:]
        /// Only explicitly chosen chats may announce mentions and replies while muted.
        var mentionsWhenMuted: [String: Bool]?
        var emoji: [String: String]? = [:]
        var themes: [String: Int]? = [:]
        /// Last shared choice, independent of a color or theme picked only on this device.
        var serverThemes: [String: Int]?
        /// A color in place of a theme, and the file of a photo behind the messages.
        var colors: [String: Int]? = [:]
        var photos: [String: String]? = [:]
        var searches: [String]? = []
        var recentChats: [String]?
        var stickerFavorites: [[String]]?
        /// Messages up to here were told of, or were there before there was anything to tell.
        var toldUntil: Double?
        var toldId: String?
        /// Notification rows are ordered by arrival, with a separate bound against imported history.
        /// Optional so device settings written by an earlier version still decode.
        var noticeRow: UInt64?
        var noticeSince: UInt64?
        /// Retry identifiers are persisted before consuming their notice rows, scoped to this account.
        var photoSaves: AutoSave.Queue?
    }

    @Published private(set) var saved = Saved()
    @Published private(set) var problem: Problem?
    @Published private(set) var dirty = false
    /// A successful read can restore the composer after a protected-file failure at launch.
    @Published private(set) var readRevision = 0
    private(set) var scope = UUID()

    enum Problem: Equatable {
        case reading, writing

        var message: String {
            switch self {
            case .reading: return "Couldn’t open saved drafts and settings on this device."
            case .writing: return "Drafts and settings have unsaved changes on this device."
            }
        }
    }

    /// The optional result means a definitely absent file, never an unreadable one.
    struct Files {
        var read: (URL) throws -> Data? = { file in
            do { return try Data(contentsOf: file) }
            catch let error as CocoaError where error.code == .fileReadNoSuchFile {
                // fileExists is false for some access failures, and for broken symlinks.
                do { _ = try FileManager.default.attributesOfItem(atPath: file.path) }
                catch let missing as CocoaError where missing.code == .fileReadNoSuchFile { return nil }
                throw error
            }
        }
        var write: (Data, URL) throws -> Void = { data, file in
            try data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        }
    }

    /// Keep only the fields and dictionary entries actually changed while the file was unavailable.
    /// Replaying these after a read preserves settings and other chats that were not yet readable.
    private struct Edits {
        private var values: [PartialKeyPath<Saved>: (inout Saved) -> Void] = [:]
        private var entries: [PartialKeyPath<Saved>: [String: (inout Saved) -> Void]] = [:]

        mutating func record(_ old: Saved, _ next: Saved) {
            value(\.offeredRestore, old, next)
            map(\.drafts, old, next)
            map(\.muted, old, next)
            map(\.mentionsWhenMuted, old, next)
            map(\.emoji, old, next)
            map(\.themes, old, next)
            map(\.serverThemes, old, next)
            map(\.colors, old, next)
            map(\.photos, old, next)
            value(\.searches, old, next)
            value(\.recentChats, old, next)
            value(\.stickerFavorites, old, next)
            value(\.toldUntil, old, next)
            value(\.toldId, old, next)
            value(\.noticeRow, old, next)
            value(\.noticeSince, old, next)
            value(\.photoSaves, old, next)
        }

        private mutating func value<T: Equatable>(_ path: WritableKeyPath<Saved, T>, _ old: Saved, _ next: Saved) {
            guard old[keyPath: path] != next[keyPath: path] else { return }
            let replacement = next[keyPath: path]
            values[path] = { $0[keyPath: path] = replacement }
        }

        private mutating func map<T: Equatable>(_ path: WritableKeyPath<Saved, [String: T]?>, _ old: Saved, _ next: Saved) {
            let before = old[keyPath: path] ?? [:], after = next[keyPath: path] ?? [:]
            for key in Set(before.keys).union(after.keys) where before[key] != after[key] {
                let replacement = after[key]
                entries[path, default: [:]][key] = { saved in
                    var all = saved[keyPath: path] ?? [:]
                    all[key] = replacement
                    saved[keyPath: path] = all
                }
            }
        }

        func applying(to stored: Saved) -> Saved {
            var result = stored
            for apply in values.values { apply(&result) }
            for map in entries.values { for apply in map.values { apply(&result) } }
            return result
        }
    }

    private struct FolderID: Equatable {
        let device, inode: UInt64
        init?(_ folder: URL) {
            guard let attributes = try? FileManager.default.attributesOfItem(atPath: folder.path),
                  let device = attributes[.systemNumber] as? NSNumber,
                  let inode = attributes[.systemFileNumber] as? NSNumber else { return nil }
            self.device = device.uint64Value; self.inode = inode.uint64Value
        }
    }

    private struct Pending {
        let saved: Saved
        let edits: Edits
        let unread: Bool
        let folderID: FolderID?
    }

    // Model retires Keep on account switches. Failed changes stay in memory for this account only.
    private static var pending: [URL: Pending] = [:]
    private let files: Files
    private var file: URL?
    private var folderID: FolderID?
    private var unread = false
    private var accepting = true
    private var edits = Edits()
    private var writing: Task<Void, Never>?

    init(files: Files = Files()) { self.files = files }

    func open(_ folder: URL) {
        let next = folder.appendingPathComponent("keep.json").standardizedFileURL
        if file == next { retry(); return }
        close()
        file = next
        folderID = FolderID(folder)
        accepting = true
        if let pending = Self.pending[next], pending.folderID == nil || folderID == nil || pending.folderID == folderID {
            saved = pending.saved; edits = pending.edits; unread = pending.unread; dirty = true
        } else { Self.pending[next] = nil }
        if read(allowMissing: !unread), dirty { write() }
    }

    func close() {
        write()
        writing?.cancel(); writing = nil
        scope = UUID()
        accepting = false
        file = nil; folderID = nil; saved = Saved(); edits = Edits()
        unread = false; dirty = false; problem = nil
    }

    /// After closing an explicitly removed account, discard its pending recovery before deleting the folder.
    static func forget(_ folder: URL) { pending[folder.appendingPathComponent("keep.json").standardizedFileURL] = nil }

    func change(_ edit: (inout Saved) -> Void) {
        guard accepting else { return }
        var next = saved
        edit(&next)
        guard next != saved else { return }
        edits.record(saved, next)
        saved = next
        dirty = true
        retain()
        writing?.cancel()
        let scope = scope
        writing = Task { [weak self] in
            do { try await Task.sleep(nanoseconds: 300_000_000) } catch { return }
            guard !Task.isCancelled, let self, self.scope == scope else { return }
            self.write()
        }
    }

    func retry() { write() }

    func write() {
        writing?.cancel(); writing = nil
        guard let file else { return }
        if unread, !read(allowMissing: false) { return }
        guard dirty else { return }
        do {
            let data = try JSONEncoder().encode(saved)
            try files.write(data, file)
            dirty = false; edits = Edits(); problem = nil
            Self.pending[file] = nil
        } catch {
            problem = .writing
            retain()
        }
    }

    @discardableResult private func read(allowMissing: Bool) -> Bool {
        guard let file else { return false }
        do {
            let stored: Saved
            if let data = try files.read(file) { stored = try JSONDecoder().decode(Saved.self, from: data) }
            else if allowMissing { stored = Saved() }
            else { throw CocoaError(.fileReadNoSuchFile) }
            saved = edits.applying(to: stored)
            unread = false
            problem = dirty ? .writing : nil
            readRevision += 1
            retain()
            return true
        } catch {
            unread = true
            problem = .reading
            retain()
            return false
        }
    }

    private func retain() {
        guard let file, dirty else { return }
        Self.pending[file] = Pending(saved: saved, edits: edits, unread: unread, folderID: folderID)
    }

    func draft(_ thread: String) -> Draft? { saved.drafts?[thread] }

    func setDraft(_ draft: Draft, _ thread: String) {
        let empty = draft.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && draft.reply == nil
        change { $0.drafts = ($0.drafts ?? [:]).merging([thread: draft]) { $1 }.filter { $0.key != thread || !empty } }
    }

    func muted(_ thread: String) -> Bool {
        guard let until = saved.muted?[thread] else { return false }
        return until < 0 || until > Date().timeIntervalSince1970
    }

    func mute(_ thread: String, until: Double?) { change { $0.muted = Self.set($0.muted, thread, until) } }
    func mentionsWhenMuted(_ thread: String) -> Bool { saved.mentionsWhenMuted?[thread] == true }
    func mentionsWhenMuted(_ thread: String, _ enabled: Bool) {
        guard !thread.isEmpty else { return }
        change { $0.mentionsWhenMuted = Self.set($0.mentionsWhenMuted, thread, enabled ? true : nil) }
        // This privacy choice must survive an immediate account switch or app termination.
        write()
    }
    func setEmoji(_ emoji: String?, _ thread: String) { change { $0.emoji = Self.set($0.emoji, thread, emoji) } }

    /// Rust returns zero until sync learns this chat, and -1 for an explicit reset.
    func serverTheme(_ received: Int?, in thread: String) -> Int? {
        guard !thread.isEmpty else { return nil }
        let savedID = saved.serverThemes?[thread]
        guard let received, received > 0 || received == -1 else { return savedID }
        let next = received > 0 ? received : nil
        if next != savedID { change { $0.serverThemes = Self.set($0.serverThemes, thread, next) } }
        return next
    }

    /// Whether this device shows a chat in a way of its own.
    func dressed(_ thread: String) -> Bool { saved.themes?[thread] != nil || saved.colors?[thread] != nil || saved.photos?[thread] != nil }

    /// A theme or a color on this device, one in place of the other. With neither, the chat's own theme is back.
    func dress(_ thread: String, theme: Int? = nil, color: Int? = nil) {
        change { $0.themes = Self.set($0.themes, thread, theme); $0.colors = Self.set($0.colors, thread, color) }
    }

    func setPhoto(_ photo: String?, _ thread: String) { change { $0.photos = Self.set($0.photos, thread, photo) } }

    func searched(_ words: String) {
        change { $0.searches = Array(([words] + ($0.searches ?? []).filter { $0.caseInsensitiveCompare(words) != .orderedSame }).prefix(8)) }
    }

    private static func set<T>(_ all: [String: T]?, _ key: String, _ value: T?) -> [String: T] {
        var all = all ?? [:]
        all[key] = value
        return all
    }
}

/// Choices for the whole app. receipts/previews are legacy migration keys only.
enum Choice {
    static let receipts = "share_activity", seeActive = "see_active", dataSaver = "data_saver", savePhotos = "save_photos"
    static let savePhotosSince = "save_photos_since"
    static let previews = "previews", notices = "notices", dark = "dark", lock = "lock", lockAfter = "lock_after", hd = "hd_photos", emoticons = "emoticons"

    static func on(_ key: String, or standard: Bool = false) -> Bool { UserDefaults.standard.object(forKey: key) as? Bool ?? standard }

    /// Enabling starts from now, including when the switch was turned off and on during a save.
    static var photoSaveStart: UInt64? { on(savePhotos) ? AutoSave.number(UserDefaults.standard.object(forKey: savePhotosSince)) : nil }

    static func chooseSavePhotos(_ enabled: Bool, at now: UInt64 = AutoSave.milliseconds()) {
        if enabled {
            let previous = AutoSave.number(UserDefaults.standard.object(forKey: savePhotosSince)) ?? 0
            UserDefaults.standard.set(NSNumber(value: max(now, previous + 1)), forKey: savePhotosSince)
        }
        // Keep the last start even while off, so another enable always invalidates pending saves.
        UserDefaults.standard.set(enabled, forKey: savePhotos)
    }
}

/// A short line over whatever is on screen.
@MainActor enum Toast {
    private static weak var shown: UIView?

    static func say(_ text: String) {
        guard !text.isEmpty, let window = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap(\.windows).first(where: \.isKeyWindow) else { return }
        shown?.removeFromSuperview()
        let label = UILabel()
        label.text = text
        label.numberOfLines = 0
        label.textAlignment = .center
        label.font = .preferredFont(forTextStyle: .subheadline)
        label.adjustsFontForContentSizeCategory = true
        label.textColor = .systemBackground
        label.translatesAutoresizingMaskIntoConstraints = false
        let box = UIView()
        box.backgroundColor = UIColor.label.withAlphaComponent(0.88)
        box.layer.cornerRadius = 18
        box.isUserInteractionEnabled = false
        box.translatesAutoresizingMaskIntoConstraints = false
        box.addSubview(label)
        window.addSubview(box)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 16), label.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -16),
            label.topAnchor.constraint(equalTo: box.topAnchor, constant: 10), label.bottomAnchor.constraint(equalTo: box.bottomAnchor, constant: -10),
            box.centerXAnchor.constraint(equalTo: window.centerXAnchor), box.topAnchor.constraint(equalTo: window.safeAreaLayoutGuide.topAnchor, constant: 8),
            box.widthAnchor.constraint(lessThanOrEqualTo: window.widthAnchor, constant: -40), box.widthAnchor.constraint(lessThanOrEqualToConstant: 460),
        ])
        shown = box
        UIAccessibility.post(notification: .announcement, argument: text)
        box.alpha = 0
        UIView.animate(withDuration: 0.2) { box.alpha = 1 }
        // Not a delayed animation: that counts as hidden from its start, and VoiceOver would never find it.
        Task {
            try? await Task.sleep(nanoseconds: UInt64((2 + Double(text.count) * 0.04) * 1_000_000_000))
            UIView.animate(withDuration: 0.3) { box.alpha = 0 } completion: { _ in box.removeFromSuperview() }
        }
    }
}
