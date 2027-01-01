import Foundation

/// The Rust half: one JSON question, one JSON answer. The questions are listed in `app_bridge.rs`
/// and, for everything about a chat, in `web_connector/app.rs`.
enum Engine {
    struct Refused: Error { let code: String }

    private static let quick = DispatchQueue(label: "engine", qos: .userInitiated, attributes: .concurrent)
    /// For questions that wait on the network, so that they never keep reading a chat waiting.
    private static let slow: OperationQueue = {
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 6
        queue.qualityOfService = .userInitiated
        return queue
    }()

    static func ask(_ question: [String: Any], slow waits: Bool = false) async throws -> [String: Any] {
        guard JSONSerialization.isValidJSONObject(question), let data = try? JSONSerialization.data(withJSONObject: question) else {
            throw Refused(code: "question")
        }
        return try await withCheckedThrowingContinuation { next in
            let work: @Sendable () -> Void = { next.resume(with: Result { try answer(data) }) }
            if waits { slow.addOperation(work) } else { quick.async(execute: work) }
        }
    }

    /// For what is worked out of the question alone, and so at once.
    static func now(_ question: [String: Any]) -> [String: Any] {
        (try? JSONSerialization.data(withJSONObject: question)).flatMap { try? answer($0) } ?? [:]
    }

    private static func answer(_ question: Data) throws -> [String: Any] {
        let pointer = question.withUnsafeBytes { bytes -> UnsafeMutablePointer<CChar>? in
            guard let base = bytes.bindMemory(to: UInt8.self).baseAddress else { return nil }
            return pigeon_ask(base, bytes.count)
        }
        guard let pointer else { throw Refused(code: "question") }
        defer { pigeon_free(pointer) }
        let data = Data(bytes: pointer, count: strlen(pointer))
        guard let value = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw Refused(code: "answer") }
        guard value["ok"] as? Bool == true else { throw Refused(code: value["error"] as? String ?? "answer") }
        return value
    }
}

typealias Row = [String: Any]

extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    /// Nil when it is missing or empty.
    func words(_ key: String) -> String? { (self[key] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    func flag(_ key: String) -> Bool { self[key] as? Bool ?? false }
    func number(_ key: String) -> Int { self[key] as? Int ?? 0 }
    func date(_ key: String) -> Date { Date(timeIntervalSince1970: (self[key] as? Double ?? 0) / 1000) }
    func row(_ key: String) -> Row? { self[key] as? Row }
    func rows(_ key: String) -> [Row] { self[key] as? [Row] ?? [] }
}

/// What a message is. The names are the engine's.
enum Kind: String {
    case text = "Text", image = "Image", video = "Video", voice = "Voice", audio = "Audio", document = "Document", sticker = "Sticker"
    case other = "Other", viewOnce = "ViewOnce", location = "Location", liveLocation = "LiveLocation", contact = "Contact", poll = "Poll"
    case invite = "Invite", camera = "Camera", gif = "Gif", bumped = "Bumped"
    case oncePhoto = "OncePhoto", onceVideo = "OnceVideo", replayPhoto = "ReplayPhoto", replayVideo = "ReplayVideo"
    case viewedPhoto = "ViewedPhoto", viewedVideo = "ViewedVideo"

    /// A photo or video that may stand in a grid and in the viewer.
    var pictured: Bool { self == .image || self == .camera || self == .video || self == .gif }
    /// Something to open once, or that was.
    var once: Bool { [.oncePhoto, .onceVideo, .replayPhoto, .replayVideo, .viewedPhoto, .viewedVideo].contains(self) }
    var viewed: Bool { self == .viewedPhoto || self == .viewedVideo }
    /// Has a file that can be opened, shared and forwarded.
    var filed: Bool { pictured || [.voice, .audio, .document, .sticker].contains(self) }

    var words: String {
        switch self {
        case .text: return ""
        case .image, .camera: return "Photo"
        case .video: return "Video"
        case .voice: return "Voice message"
        case .audio: return "Audio"
        case .document: return "File"
        case .sticker: return "Sticker"
        case .gif: return "GIF"
        case .location: return "Location"
        case .liveLocation: return "Live location"
        case .contact: return "Contact"
        case .poll: return "Poll"
        case .invite: return "Group invite"
        case .bumped: return "Bumped a message"
        case .viewOnce, .oncePhoto, .onceVideo, .replayPhoto, .replayVideo: return "View once message"
        case .viewedPhoto, .viewedVideo: return "Opened"
        case .other: return "Attachment"
        }
    }
}

enum Lists: String, Hashable { case chats, requests, spam, archived, unread }

/// Which chat a screen is about.
struct Spot: Hashable {
    static let pageSize = 60
    let id: String
    var name: String
    var encrypted = false, group = false
    /// The message to open at.
    var jump: String?
    /// Keep the list's divider even when the chat is outside the loaded main inbox.
    var firstUnread: String?
    var replyOnOpen = false

    /// A new destination must not inherit an earlier unread jump or reply.
    func showing(_ message: String, reply: Bool = false) -> Spot {
        Spot(id: id, name: name, encrypted: encrypted, group: group, jump: message, replyOnOpen: reply)
    }
}

struct Chat: Identifiable, Equatable {
    let id, name, line: String
    let encrypted, group, unread, pinned, muted: Bool
    let firstUnread: String?
    let unreadCount: Int
    let at: Date
    /// The account wrote the newest message, and what became of it.
    let own, delivered, seen: Bool

    var spot: Spot { Spot(id: id, name: name, encrypted: encrypted, group: group) }

    /// Only list opens start a long backlog at the first unread message.
    var listSpot: Spot {
        var target = spot
        target.firstUnread = firstUnread
        if unreadCount > Spot.pageSize { target.jump = firstUnread }
        return target
    }

    init(_ row: Row, me: String) {
        id = row.text("id")
        name = row.words("name") ?? "Messenger user"
        encrypted = row.flag("encrypted")
        group = row.flag("group")
        unreadCount = max(0, row.number("unread"))
        unread = unreadCount > 0 || row.flag("marked")
        pinned = row.flag("pinned")
        muted = row.flag("muted")
        firstUnread = unreadCount > 0 ? row.words("first_unread") : nil
        at = row.date("at")
        let reached = row.row("reached")
        delivered = reached?.flag("delivered") ?? false
        seen = reached?.flag("seen") ?? false
        let sender = row.text("sender")
        own = sender == me
        let unsent = row.flag("unsent")
        let kind = Kind(rawValue: row.text("kind")) ?? .text
        let text = unsent ? "Unsent a message" : row.words("excerpt") ?? (row.flag("card") ? "Link" : kind.words)
        let first = row.words("sender_name")?.split(separator: " ").first.map(String.init)
        if text.isEmpty { line = "" }
        else if own { line = "You: " + text }
        else if group, let first, !sender.isEmpty { line = first + ": " + text }
        else { line = text }
    }
}

struct Poll: Equatable {
    struct Option: Equatable, Identifiable { let id: Int; let text: String; let votes: Int; let mine: Bool; let voters, voterIDs: [String] }
    let id: Int, question: String, options: [Option]
    /// Votes can be sent.
    let open: Bool

    init(_ row: Row, open: Bool) {
        id = row.number("id")
        question = row.text("question")
        self.open = open
        options = row.rows("options").map {
            Option(id: $0.number("id"), text: $0.text("text"), votes: $0.number("votes"), mine: $0.flag("mine"), voters: $0["voters"] as? [String] ?? [], voterIDs: $0["voter_ids"] as? [String] ?? [])
        }
    }

    /// How many people voted. One can choose several options. No fewer than the votes of the leading one.
    var people: Int { max(options.map(\.votes).max() ?? 0, Set(options.flatMap(\.voterIDs)).count) }

    /// Options a card in the chat shows.
    static let short = 3

    /// The options a card shows, in their order: the own votes first of all, then those that lead.
    var leading: [Option] {
        let ranked = options.enumerated().sorted { a, b in
            if a.element.mine != b.element.mine { return a.element.mine }
            return a.element.votes != b.element.votes ? a.element.votes > b.element.votes : a.offset < b.offset
        }
        return ranked.prefix(Poll.short).sorted { $0.offset < $1.offset }.map(\.element)
    }
}

struct Message: Identifiable, Equatable {
    struct Reader: Identifiable, Equatable { let id: String; let name: String? }
    struct Quote: Equatable { let id, text: String; let name: String?; let own: Bool }
    struct Card: Equatable { let title, subtitle, url, host: String; let picture: Bool }
    struct Place: Equatable { let latitude, longitude: Double; let name, address: String }
    struct Contact: Equatable { let name: String; let mails, phones: [String] }
    struct PhotoSet: Equatable { let id: String; let index: Int }

    let id, thread, sender, body: String
    let kind: Kind
    let senderName, reactions, mine, seenBy: String?
    let readers: [Reader]
    let moreReaders: Int
    let own, event, edited, unsent, delivered, seen, pinned, forwarded: Bool
    let reply: Quote?
    let mentions: [NSRange]
    /// Whom each of them names; empty for everyone.
    let mentioned: [String]
    let card: Card?
    let place: Place?
    let contact: Contact?
    let poll: Poll?
    /// Photos and videos sent together, in the order they were picked.
    let set: PhotoSet?
    let earlier, large: Int
    let at: Date

    init(_ row: Row, me: String) {
        id = row.text("id")
        thread = row.text("thread")
        sender = row.text("sender")
        body = row.text("body")
        kind = Kind(rawValue: row.text("kind")) ?? (row["kind"] == nil ? .text : .other)
        senderName = row.words("sender_name")
        reactions = row.words("reactions")
        mine = row.words("mine")
        seenBy = row.words("seen_by")
        readers = row.rows("readers").compactMap { reader in
            reader.words("id").map { Reader(id: $0, name: reader.words("name")) }
        }
        moreReaders = max(0, row.number("more_readers"))
        own = sender == me
        event = row.flag("event")
        edited = row.flag("edited")
        unsent = row.flag("unsent")
        delivered = row.flag("delivered")
        seen = row.flag("seen")
        pinned = row.flag("pinned")
        forwarded = row.flag("forwarded")
        at = row.date("at")
        earlier = row.number("earlier")
        large = row.number("large")
        if let together = row.row("set"), let id = together.words("id"), let index = together["index"] as? Int, index >= 0 {
            set = PhotoSet(id: id, index: index)
        } else { set = nil }
        reply = row.row("reply").map {
            Quote(id: $0.text("id"), text: $0.words("excerpt") ?? "Original message", name: $0.words("name"), own: $0.text("sender") == me)
        }
        mentions = (row["mentions"] as? [[Int]] ?? []).filter { $0.count == 2 }.map { NSRange(location: $0[0], length: $0[1]) }
        mentioned = row["mentioned"] as? [String] ?? []
        card = row.row("card").map {
            Card(title: $0.text("title"), subtitle: $0.text("subtitle"), url: $0.text("url"), host: $0.text("host"), picture: $0.flag("picture"))
        }
        place = row.row("place").map {
            Place(latitude: $0["latitude"] as? Double ?? 0, longitude: $0["longitude"] as? Double ?? 0, name: $0.text("name"), address: $0.text("address"))
        }
        contact = row.row("contact").map { found in
            let details = found.rows("details")
            return Contact(name: found.text("name"), mails: details.filter { $0.flag("mail") }.map { $0.text("value") },
                           phones: details.filter { !$0.flag("mail") }.map { $0.text("value") })
        }
        if let open = row.row("poll") { poll = Poll(open, open: true) }
        else if let sealed = row.row("sealed_poll") { poll = Poll(sealed, open: false) }
        else if let words = row.row("poll_text") {
            poll = Poll(["question": words.text("question"), "options": (words["options"] as? [String] ?? []).enumerated().map { ["id": $0.offset, "text": $0.element] as Row }], open: false)
        } else { poll = nil }
    }

    /// One line that stands for the message in a list, a quote or a notice.
    var short: String { unsent ? "Unsent a message" : body.isEmpty ? card?.title ?? kind.words : body }
    var delivery: String? {
        guard own, !event, !unsent else { return nil }
        return seenBy ?? (seen ? "Seen" : delivered ? "Delivered" : "Sent")
    }
    var spoken: String {
        let line = (forwarded && !unsent ? "Forwarded, " : "") + (own ? "You" : senderName ?? "") + ": " + short
        return [line, at.formatted(date: .omitted, time: .shortened), delivery].compactMap { $0 }.joined(separator: ", ")
    }

    /// The faces mark where each reader stopped. The delivery summary can include people who read further.
    func readerLabel(name: (Reader) -> String) -> String {
        let names = readers.map(name).filter { !$0.isEmpty }
        let other = readers.count - names.count + moreReaders
        if names.isEmpty { return other == 1 ? "Seen by 1 person" : "Seen by \(other) people" }
        return "Seen by " + names.joined(separator: ", ") + (other > 0 ? " and \(other) more" : "")
    }

    /// One to three emoji and nothing else are shown large.
    var jumbo: Bool {
        guard kind == .text, card == nil, !body.isEmpty else { return false }
        return large > 0 || DrawnFace.alone(body) || body.count <= 3 && body.allSatisfy(\.isEmoji)
    }
}

extension Character {
    var isEmoji: Bool {
        guard let first = unicodeScalars.first else { return false }
        return first.properties.isEmojiPresentation || first.properties.isEmoji && (unicodeScalars.count > 1 || first.value > 0x238c)
    }
}

/// Someone the account knows, or found.
struct Person: Identifiable, Hashable {
    let id, name: String
    var context = ""
    var thread: String?

    init(_ row: Row) {
        id = row.text("id")
        name = row.words("name") ?? "Messenger user"
        context = row.text("context")
        thread = row.words("thread")
    }
}

/// Everything saved about one chat, and what may be changed in it. The rules are those of the
/// Android app's `ChatManageFlow`.
struct Info: Equatable {
    struct Member: Identifiable, Equatable {
        let id, name, nickname: String
        let admin: Bool
        var shown: String { !nickname.isEmpty ? nickname : !name.isEmpty ? name : "Messenger user" }
    }

    let encrypted, group, member, listed, blocked, restricted, admin, receiptsOff, disappearing: Bool
    let kind, sendKind, removal: Int
    let folder, peer, name, invite: String
    let mutedUntil: Double
    let approval: Bool?
    let timer: Int
    let members: [Member]
    private let sealed: Set<Int>

    init(_ row: Row) {
        encrypted = row.flag("encrypted")
        group = row.flag("group")
        member = row.flag("member")
        listed = row.flag("listed")
        blocked = row.flag("blocked")
        restricted = row.flag("restricted")
        admin = row.flag("admin")
        receiptsOff = row.flag("receipts_off")
        disappearing = row.flag("disappearing")
        kind = row.number("kind")
        sendKind = row.number("send_kind")
        removal = row.number("removal")
        folder = row.text("folder")
        peer = row.text("peer")
        name = row.text("name")
        invite = row.text("invite")
        mutedUntil = row["mute_until_ms"] as? Double ?? 0
        approval = row["approval"] as? Bool
        timer = row["timer"] as? Int ?? -1
        sealed = Set(row["sealed_settings"] as? [Int] ?? [])
        members = row.rows("members").map { Member(id: $0.text("id"), name: $0.text("name"), nickname: $0.text("nickname"), admin: $0.flag("admin")) }
    }

    var single: Bool { kind == 1 || kind == 15 }
    var known: Bool { !encrypted && (kind == 1 || kind == 2) || encrypted && (kind == 15 || kind == 16) }
    var request: Bool { folder == "requests" || folder == "spam" }
    var held: Bool { request || folder == "hidden" }
    var plainGroup: Bool { !encrypted && kind == 2 && member }
    var sealedGroup: Bool { encrypted && kind == 16 && member }
    private var inside: Bool { member || single && !listed }

    var title: String { members.first { $0.id == peer && !peer.isEmpty }?.shown ?? (name.isEmpty ? "Messenger user" : name) }
    /// The other person, or a plain stand-in while no name is saved.
    var who: String { title == "Messenger user" ? "this person" : title }
    var muted: Bool { mutedUntil == -1 || mutedUntil > Date().timeIntervalSince1970 * 1000 }

    var accept: Bool { known && request }
    var manageGroup: Bool { !held && (plainGroup || sealedGroup) }
    var nicknames: Bool { known && !held && single && !peer.isEmpty && inside && (!encrypted || sealed.contains(13)) }
    var emoji: Bool { known && !held && inside && !blocked && (!encrypted || sealed.contains(14)) }
    var theme: Bool { known && !held && inside && !blocked && (!encrypted || sealed.contains(16)) }
    /// The account can mute it. Otherwise only this device can.
    var mute: Bool { known && !held && !encrypted && inside }
    var timed: Bool { encrypted && kind == 15 && !held && !blocked }
    var archive: Bool { known && folder == "inbox" && (!encrypted || sealed.contains(19)) }
    var unarchive: Bool { known && folder == "archived" && (!encrypted || sealed.contains(20)) }
    var leave: Bool { manageGroup }
    var restrict: Bool { known && !held && single && !peer.isEmpty && !blocked && !restricted }
    var unrestrict: Bool { known && single && !peer.isEmpty && !blocked && restricted }
    var block: Bool { known && !peer.isEmpty && !blocked }
    var unblock: Bool { known && !peer.isEmpty && blocked }
    var delete: Bool { known && (!encrypted || kind == 16 || listed) }
    var changeApproval: Bool { plainGroup && !held && admin && approval != nil }
    var polls: Bool { plainGroup && !held }
    var receipts: Bool { known && !held && !blocked && !restricted }
    var pinnable: Bool { !held && !restricted && folder != "archived" }
}

enum Words {
    /// Why a chat cannot be written in, by the engine's `send_kind`; nil when it can.
    static func closed(_ kind: Int) -> String? {
        switch kind {
        case 1, 2, 3, 4: return nil
        case 6: return "You blocked this person."
        default: return "You can’t reply in this chat."
        }
    }

    /// Today the time, this week the day, this year the date.
    static func when(_ date: Date, now: Date = Date()) -> String {
        let calendar = Calendar.current
        guard date.timeIntervalSince1970 > 0 else { return "" }
        if calendar.isDate(date, inSameDayAs: now) { return date.formatted(date: .omitted, time: .shortened) }
        if date < now, let week = calendar.date(byAdding: .day, value: -6, to: calendar.startOfDay(for: now)), date >= week {
            return date.formatted(.dateTime.weekday(.abbreviated))
        }
        if calendar.component(.year, from: date) == calendar.component(.year, from: now) { return date.formatted(.dateTime.day().month(.abbreviated)) }
        return date.formatted(.dateTime.day().month(.abbreviated).year())
    }

    /// The line between messages of different times.
    static func divider(_ date: Date) -> String {
        let time = date.formatted(date: .omitted, time: .shortened)
        return Calendar.current.isDateInToday(date) ? time : when(date) + ", " + time
    }

    static func active(until: Date, last: Date?, now: Date = Date()) -> String {
        if until > now { return "Active now" }
        guard let last else { return "" }
        let minutes = max(1, Int(now.timeIntervalSince(last) / 60))
        if minutes < 60 { return minutes == 1 ? "Active 1 minute ago" : "Active \(minutes) minutes ago" }
        let hours = minutes / 60
        return hours >= 24 ? "" : hours == 1 ? "Active 1 hour ago" : "Active \(hours) hours ago"
    }

    static func length(_ seconds: Int) -> String {
        let (n, unit) = seconds % 86_400 == 0 && seconds > 86_400 ? (seconds / 86_400, "day") : seconds % 3_600 == 0 ? (seconds / 3_600, "hour")
            : seconds % 60 == 0 ? (seconds / 60, "minute") : (seconds, "second")
        return "\(n) \(unit)" + (n == 1 ? "" : "s")
    }

    static func clock(_ seconds: Double) -> String {
        let whole = Int(max(0, seconds).rounded())
        return String(format: "%d:%02d", whole / 60, whole % 60)
    }

    static func size(_ bytes: Int) -> String { ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file) }
}
