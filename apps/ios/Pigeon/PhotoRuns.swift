import Foundation

/// One row of a chat: a message, or photos sent together.
struct Line: Identifiable, Equatable {
    /// Its oldest message in history, even when selection order puts another photo first.
    let id: String
    /// The newest message in history, which carries the row's delivery and read status.
    let message: Message
    /// Selection order; empty for a single message.
    var photos: [Message] = []
    var time: String?
    var unread = false
    var first = true, last = true
    var ids: [String] { photos.isEmpty ? [message.id] : photos.map(\.id) }
}

/// The rules of messenger-app/photos.rs, shared by the conversation and its media viewer.
enum PhotoRuns {
    struct Run {
        let first, newest: Message
        let photos: [Message]
    }

    private static func tiled(_ message: Message) -> Bool {
        [.image, .camera, .video].contains(message.kind) && message.body.isEmpty && message.reply == nil
            && message.card == nil && !message.unsent && !message.event
    }

    private static func joins(_ one: Message, _ next: Message) -> Bool {
        guard one.sender == next.sender, one.thread == next.thread else { return false }
        switch (one.set, next.set) {
        case let (.some(one), .some(next)): return one.id == next.id
        case (nil, nil):
            // Round back to the engine's integer milliseconds before comparing the strict boundary.
            let a = (one.at.timeIntervalSince1970 * 1000).rounded()
            let b = (next.at.timeIntervalSince1970 * 1000).rounded()
            return abs(b - a) < 100
        default: return false
        }
    }

    /// From newest-first history, rows in reading order. Neither filtering nor sorting may bridge a divider.
    static func arrange(_ newestFirst: [Message], firstUnread: String? = nil) -> [Run] {
        var result: [Run] = [], from = 0
        result.reserveCapacity(newestFirst.count)
        // Reverse the indices once. Avoid a second copy of every message in the chat.
        func row(_ index: Int) -> Message { newestFirst[newestFirst.count - 1 - index] }
        while from < newestFirst.count {
            let first = row(from)
            var end = from + 1
            while end < newestFirst.count, tiled(row(end - 1)), tiled(row(end)), row(end).id != firstUnread,
                  joins(row(end - 1), row(end)) { end += 1 }
            if end == from + 1 {
                result.append(Run(first: first, newest: first, photos: [first]))
                from = end
                continue
            }
            // Swift's stable tie break is made explicit: old sets can have duplicate indexes.
            let picked = (from..<end).map(row).enumerated().sorted { a, b in
                let one = a.element.set?.index ?? 0, next = b.element.set?.index ?? 0
                return one == next ? a.offset < b.offset : one < next
            }.map(\.element)
            result.append(Run(first: first, newest: row(end - 1), photos: picked))
            from = end
        }
        return result
    }

    static func lines(_ rows: [Message], firstUnread: String?) -> [Line] {
        var result: [Line] = []
        let calendar = Calendar.current
        result.reserveCapacity(rows.count)
        for run in arrange(rows, firstUnread: firstUnread) {
            var line = Line(id: run.first.id, message: run.newest, photos: run.photos.count > 1 ? run.photos : [])
            if let before = result.last {
                if run.first.at.timeIntervalSince(before.message.at) > 3600 || !calendar.isDate(run.first.at, inSameDayAs: before.message.at) {
                    line.time = Words.divider(run.first.at)
                }
            } else { line.time = Words.divider(run.first.at) }
            line.unread = run.first.id == firstUnread
            if let before = result.last, line.time == nil, !line.unread, before.message.sender == line.message.sender,
               before.message.thread == line.message.thread, !before.message.event, !line.message.event,
               run.first.at.timeIntervalSince(before.message.at) < 600 {
                line.first = false
                result[result.count - 1].last = false
            }
            result.append(line)
        }
        return result.reversed()
    }

    /// Only the oldest run can join photos in an earlier page or lose its date divider.
    /// Rebuild it in timestamp order, keeping its grouping with the next newer bubble.
    static func extending(_ lines: [Line], rows: [Message], with older: [Message], firstUnread: String?) -> [Line] {
        guard let edge = lines.last else { return Self.lines(older, firstUnread: firstUnread) }
        let joined = Array(rows.suffix(max(1, edge.photos.count))) + older
        var tail = Self.lines(joined, firstUnread: firstUnread)
        tail[0].last = edge.last
        var result = lines
        result.replaceSubrange((lines.count - 1)..., with: tail)
        return result
    }

    /// TabView puts earlier entries on the left, as Android ViewerMath does with older media.
    /// A chat follows selection order within its photo rows; a newest-first gallery keeps its time/ID order.
    static func gallery(_ rows: [Message], start: Message, listed: Bool = false, firstUnread: String? = nil) -> [Message] {
        let ordered = listed ? Array(rows.reversed()) : arrange(rows, firstUnread: firstUnread).flatMap(\.photos)
        var seen: Set<String> = []
        let found = ordered.filter {
            $0.thread == start.thread && $0.kind.pictured && !$0.unsent && !$0.event && seen.insert($0.id).inserted
        }
        return found.contains { $0.id == start.id } ? found : [start]
    }

    static func title(_ photos: [Message]) -> String {
        let videos = photos.filter { $0.kind == .video }.count
        return "\(photos.count) " + (videos == photos.count ? "videos" : videos == 0 ? "photos" : "photos and videos")
    }

    static func position(_ photo: Message, at index: Int, count: Int) -> String {
        "\(photo.kind.words) \(index + 1) of \(count)"
    }
}
