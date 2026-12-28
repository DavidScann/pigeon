import SwiftUI

/// One row of a chat: a message, or photos sent together.
struct Line: Identifiable, Equatable {
    let id: String
    /// The message, the newest one of several photos.
    let message: Message
    /// Oldest first; empty for a single message.
    var photos: [Message] = []
    /// What stands above it.
    var time: String?
    var unread = false
    /// Whether it starts or ends what one person wrote in one go.
    var first = true, last = true
    var ids: [String] { photos.isEmpty ? [message.id] : photos.map(\.id) }
}

/// What one open chat holds.
@MainActor final class Conversation: ObservableObject {
    let spot: Spot
    @Published private(set) var rows: [Message] = []
    /// Newest first, as the rows.
    @Published private(set) var lines: [Line] = []
    @Published private(set) var info: Info?
    @Published private(set) var loaded = false
    @Published private(set) var fetching = false
    /// The message just jumped to.
    @Published var marked: String?
    /// Whose reactions are looked at.
    @Published var people: Message?
    @Published private(set) var theme: Int?
    @Published private(set) var color: Int?
    @Published private(set) var emoji: String?
    private var more = false, complete = false
    private var count = 60
    private var reading = false, again = false
    private var askedAt: String?
    private var firstUnread: String?

    init(_ spot: Spot) { self.spot = spot }

    var kind: Int? { info?.sendKind }

    /// Reads what is saved now. One that comes while another runs is run after it.
    func read(_ model: Model, seen: Bool = true) async {
        guard !reading else { again = true; return }
        reading = true
        repeat {
            again = false
            if !loaded { firstUnread = model.chats.first { $0.id == spot.id }?.firstUnread }
            if let row = try? await model.ask("info", in: spot.id) {
                let fresh = Info(row)
                if fresh != info { info = fresh }
                if let look = row.row("look") {
                    let next = (look["theme"] as? Int, look["color"] as? Int, look.words("emoji"))
                    if next.0 != theme { theme = next.0 }
                    if next.1 != color { color = next.1 }
                    if next.2 != emoji { emoji = next.2 }
                }
            }
            guard let page = await model.messages(spot.id, count: count) else { continue }
            more = page.more
            if page.rows != rows {
                rows = page.rows
                lines = Self.lines(rows, firstUnread: firstUnread)
            }
            loaded = true
            model.outbox.read(rows)
            if seen, let newest = rows.first, UIApplication.shared.applicationState == .active {
                await model.viewed(spot.id, newest.id)
                _ = try? await model.ask("seen", ["message": newest.id], in: spot.id)
            }
        } while again
        reading = false
    }

    /// The oldest row is on screen: more of the saved ones, else the server's.
    func reachedTop(_ model: Model) async {
        if more {
            count += 80
            await read(model, seen: false)
            return
        }
        guard loaded, !fetching, !complete, model.online, let oldest = rows.last, askedAt != oldest.id else { return }
        askedAt = oldest.id
        guard var state = (try? await model.ask("older", ["shown_ms": Int(oldest.at.timeIntervalSince1970 * 1000)], in: spot.id))?.number("state") else { return }
        fetching = state == 1
        for _ in 0..<60 where state == 1 {
            try? await Task.sleep(nanoseconds: 500_000_000)
            state = (try? await model.ask("older_state", in: spot.id))?.number("state") ?? 4
        }
        fetching = false
        complete = state == 3
        if state == 4 { askedAt = nil }
        if state == 2 || state == 5 { count += 60 }
        await read(model, seen: false)
    }

    /// Reads back until this message is among the rows. False when it is not saved.
    func find(_ id: String, _ model: Model) async -> Bool {
        while !rows.contains(where: { $0.id == id }) {
            guard more, count < 6000 else { return false }
            count += 400
            await read(model, seen: false)
        }
        return true
    }

    func line(of id: String) -> String? { lines.first { $0.ids.contains(id) }?.id }
    func message(_ id: String) -> Message? { rows.first { $0.id == id } }

    private static func tiled(_ message: Message) -> Bool { message.kind.pictured && message.body.isEmpty && message.reply == nil && !message.unsent && !message.event }

    static func lines(_ rows: [Message], firstUnread: String?) -> [Line] {
        var out: [Line] = []
        let old = Array(rows.reversed())
        var at = 0
        while at < old.count {
            var end = at + 1
            if tiled(old[at]) {
                while end < old.count, tiled(old[end]), old[end].sender == old[at].sender, old[end].id != firstUnread,
                      old[end].at.timeIntervalSince(old[end - 1].at) < 120 { end += 1 }
            }
            let run = Array(old[at..<end])
            var line = Line(id: run[0].id, message: run[run.count - 1], photos: run.count > 1 ? run : [])
            if let before = out.last {
                if run[0].at.timeIntervalSince(before.message.at) > 3600 || !Calendar.current.isDate(run[0].at, inSameDayAs: before.message.at) { line.time = Words.divider(run[0].at) }
            } else { line.time = Words.divider(run[0].at) }
            line.unread = run[0].id == firstUnread
            if let before = out.last, line.time == nil, !line.unread, before.message.sender == line.message.sender, !before.message.event, !line.message.event,
               run[0].at.timeIntervalSince(before.message.at) < 600 {
                line.first = false
                out[out.count - 1].last = false
            }
            out.append(line)
            at = end
        }
        return out.reversed()
    }
}
