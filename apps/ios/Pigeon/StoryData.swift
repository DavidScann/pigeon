import Foundation

/// The ten fields of a Rust `story_cards` line. The last field may contain tabs and newlines.
struct StoryCard: Identifiable, Equatable {
    enum Kind: String { case photo, video, note }
    let parts: [String]
    let kind: Kind
    let at: Date
    var seen: Bool

    var person: String { parts[0] }
    var id: String { parts[1] }
    var answer: Bool { parts[4] == "1" }

    init?(_ line: String, opened: Set<String> = []) {
        let fields = line.split(separator: "\t", maxSplits: 9, omittingEmptySubsequences: false).map(String.init)
        guard fields.count == 10, !fields[0].isEmpty, !fields[1].isEmpty,
              let seconds = Int64(fields[2]), (0...253_402_300_799).contains(seconds),
              ["0", "1"].contains(fields[3]), ["0", "1"].contains(fields[4]),
              let kind = Kind(rawValue: fields[5]),
              fields[8].isEmpty || Int(fields[8]).map({ $0 >= 0 }) == true else { return nil }
        parts = fields
        self.kind = kind
        at = Date(timeIntervalSince1970: Double(seconds))
        seen = fields[3] == "1" || opened.contains(fields[1])
    }
}

/// A note is passed intact to the separate note sheet, including its Rust identifiers.
struct NoteEntry: Identifiable, Equatable {
    let person: String
    let name: String
    let own: Bool
    let parts: [String]
    var thread: String? = nil

    var id: String { storyID }
    var storyID: String { parts.count == 10 ? parts[1] : "" }
    var text: String { parts.count == 10 ? parts[9] : "" }
    var title: String { parts.count == 10 ? parts[6] : "" }
    var artist: String { parts.count == 10 ? parts[7] : "" }
    var from: Int? { parts.count == 10 ? Int(parts[8]) : nil }
    var at: Date { Date(timeIntervalSince1970: parts.count == 10 ? Double(parts[2]) ?? 0 : 0) }
    var answer: Bool { parts.count == 10 && parts[4] == "1" }

    var words: String {
        let song = title.isEmpty ? "" : "♪ " + title + (artist.isEmpty ? "" : " · " + artist)
        return [text, song].filter { !$0.isEmpty }.joined(separator: "\n")
    }
}

struct StoryPerson: Identifiable, Equatable {
    let id: String
    let name: String
    let up: Bool
    let seenFirst: Bool
    var own = false
    /// Nil means this person's cards have not loaded successfully.
    var cards: [StoryCard]?

    var stories: [StoryCard] { (cards ?? []).filter { $0.kind != .note } }
    var note: NoteEntry? {
        guard let card = cards?.first(where: { $0.kind == .note }) else { return nil }
        return NoteEntry(person: id, name: name, own: own, parts: card.parts)
    }
    var ring: Bool { cards == nil ? up : !stories.isEmpty }
    var unseen: Bool { cards == nil ? up && !seenFirst : stories.contains { !$0.seen } }
    var start: Int { stories.firstIndex { !$0.seen } ?? 0 }
}

/// Presence is available before the tray arrives. A chat shortcut and the same
/// person's note have different tap targets, so a lazy row must not reuse their views.
enum StoryTile<Contact: Identifiable>: Identifiable where Contact.ID == String {
    case updates(StoryPerson, Contact?)
    case shortcut(Contact)

    enum ID: Hashable { case updates(String), shortcut(String) }
    var id: ID {
        switch self {
        case .updates(let person, _): return .updates(person.id)
        case .shortcut(let contact): return .shortcut(contact.id)
        }
    }

    static func row(_ people: [StoryPerson], contacts: [Contact]) -> [Self] {
        let activity = Dictionary(contacts.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var shown = Set<String>()
        var tiles: [Self] = []
        for person in people where shown.insert(person.id).inserted {
            tiles.append(.updates(person, activity[person.id]))
        }
        for contact in contacts where shown.insert(contact.id).inserted { tiles.append(.shortcut(contact)) }
        return tiles
    }
}

enum StoryLines {
    static let together = 5, most = 40

    static func people(_ lines: [String], account: String) -> [StoryPerson] {
        var ids = Set<String>()
        return lines.compactMap { line in
            let fields = line.components(separatedBy: "\t")
            guard fields.count == 4, !fields[0].isEmpty,
                  ["0", "1"].contains(fields[2]), ["0", "1"].contains(fields[3]),
                  ids.insert(fields[0]).inserted else { return nil }
            return StoryPerson(id: fields[0], name: fields[1].isEmpty ? "Messenger user" : fields[1],
                up: fields[2] == "1", seenFirst: fields[3] == "1", own: fields[0] == account)
        }
    }

    /// An empty successful response clears the requested cards; failed reads never call this.
    static func fill(_ people: inout [StoryPerson], asked: [String], lines: [String], opened: Set<String>,
                     notesLoaded: Bool = true, storiesLoaded: Bool = true) {
        let wanted = Set(asked)
        var groups: [String: [StoryCard]] = [:], ids = Set<String>()
        for line in lines {
            guard let card = StoryCard(line, opened: opened), wanted.contains(card.person),
                  ids.insert(card.person + "\t" + card.id).inserted else { continue }
            groups[card.person, default: []].append(card)
        }
        for index in people.indices where wanted.contains(people[index].id) {
            let held = people[index].cards
            var found = (groups[people[index].id] ?? []).filter { $0.kind == .note ? notesLoaded : storiesLoaded }
            found += (held ?? []).filter { $0.kind == .note ? !notesLoaded : !storiesLoaded }
            if notesLoaded || storiesLoaded || held != nil { people[index].cards = found }
        }
    }

    static func groups(_ people: [StoryPerson]) -> [[String]] {
        let ids = Array(people.filter(\.up).prefix(most).map(\.id))
        return stride(from: 0, to: ids.count, by: together).map { Array(ids[$0..<min($0 + together, ids.count)]) }
    }
}

/// The first unread story of the chosen person, then each following person's first unread story.
struct StoryCursor: Equatable {
    private(set) var people: [StoryPerson]
    private(set) var person: Int
    private(set) var card: Int

    init?(people: [StoryPerson], start: String) {
        let viewable = people.filter { !$0.stories.isEmpty }
        guard let index = viewable.firstIndex(where: { $0.id == start }) else { return nil }
        self.people = viewable
        person = index
        card = viewable[index].start
    }

    var who: StoryPerson { people[person] }
    var shown: StoryCard { who.stories[card] }

    /// False means the last story has ended and the viewer should close.
    mutating func move(_ direction: Int) -> Bool {
        if direction < 0 {
            if card > 0 { card -= 1 }
            else if person > 0 { person -= 1; card = who.stories.count - 1 }
        } else {
            if card + 1 < who.stories.count { card += 1 }
            else if person + 1 < people.count { person += 1; card = who.start }
            else { return false }
        }
        return true
    }
}

/// Local viewing still changes a ring while receipts are off. Each receipt is attempted once.
struct StoryReads {
    private(set) var opened = Set<String>()
    private(set) var attempted = Set<String>()

    mutating func view(_ story: String, own: Bool, sharing: Bool, online: Bool) -> Bool {
        guard !story.isEmpty else { return false }
        opened.insert(story)
        return !own && sharing && online && attempted.insert(story).inserted
    }
}

/// A mutation's acknowledgement is intentionally different from the bridge envelope's `ok`.
enum StoryMutation: Equatable {
    case done, refused, unknown

    init(_ code: Int?) {
        switch code { case 0: self = .done; case 1: self = .refused; default: self = .unknown }
    }

    /// Only a definite refusal makes it safe to offer the same draft again.
    var restoreDraft: Bool { self == .refused }
}

struct StoryAudience: Equatable {
    let name: String
    let about: String

    init?(_ row: [String: Any]) {
        guard let name = row["name"] as? String, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              let about = row["about"] as? String else { return nil }
        self.name = name; self.about = about
    }
}

struct StoryClock {
    static let photoSeconds = 6.0
    private(set) var elapsed = 0.0

    mutating func tick(_ seconds: Double, ready: Bool, paused: Bool) {
        guard ready, !paused, seconds.isFinite, seconds > 0 else { return }
        elapsed = min(Self.photoSeconds, elapsed + seconds)
    }

    var progress: Double { elapsed / Self.photoSeconds }
    var finished: Bool { elapsed >= Self.photoSeconds }
}

enum StoryPhotoLayout {
    static let width = 1080.0, height = 1920.0

    /// Aspect fit on the same portrait canvas as Android, without cropping the original.
    static func fit(width: Double, height: Double) -> (x: Double, y: Double, width: Double, height: Double)? {
        guard width.isFinite, height.isFinite, width > 0, height > 0 else { return nil }
        let scale = min(Self.width / width, Self.height / height)
        let wide = width * scale, high = height * scale
        return ((Self.width - wide) / 2, (Self.height - high) / 2, wide, high)
    }
}
