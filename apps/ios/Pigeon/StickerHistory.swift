import Foundation

/// The inbox returns valid favorites first, followed by recent non-favorites.
/// Order each list separately and store only references in the account folder.
struct StickerHistory {
    struct Entry {
        let thread, id: String
        let at: Int
        var pair: [String] { [thread, id] }
    }
    private static let limit = 24
    private let entries: [Entry]

    init(_ rows: [[String: Any]] = []) {
        var seen = Set<[String]>()
        entries = rows.compactMap { row -> Entry? in
            guard let thread = row["thread"] as? String, !thread.isEmpty,
                  let id = row["id"] as? String, !id.isEmpty,
                  seen.insert([thread, id]).inserted else { return nil }
            return Entry(thread: thread, id: id, at: row["at"] as? Int ?? 0)
        }.sorted { $0.at == $1.at ? $0.id > $1.id : $0.at > $1.at }
    }

    var recent: [Entry] { Array(entries.prefix(Self.limit)) }

    func favorites(_ saved: [[String]]) -> [Entry] {
        saved.compactMap { pair in entries.first { $0.pair == pair } }
    }

    static func toggling(_ pair: [String], in saved: [[String]]) -> [[String]] {
        saved.contains(pair) ? saved.filter { $0 != pair } : Array(([pair] + saved).prefix(limit))
    }
}
