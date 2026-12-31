import SwiftUI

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
    /// When the newest messages start that are here without a hole, in milliseconds, or 0.
    private var floor = 0
    /// Whether a message was looked for behind a hole: then what is saved there shows too.
    private var beyond = false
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
            // Its pinned messages that are not saved here are fetched.
            if !loaded { _ = try? await model.ask("pins", in: spot.id) }
            guard let page = await model.messages(spot.id, count: count) else { continue }
            more = page.more
            floor = (try? await model.ask("edges", in: spot.id))?.number("from_ms") ?? 0
            var fresh = page.rows
            if floor > 0, !beyond, model.online {
                // Nothing that is on screen goes away when a message comes that leaves a hole before it.
                let start = min(floor, loaded ? rows.last.map(milliseconds) ?? floor : floor)
                fresh = fresh.filter { milliseconds($0) >= start }
                if fresh.count < page.rows.count { more = false }
            }
            if fresh != rows {
                rows = fresh
                lines = Self.lines(rows, firstUnread: firstUnread)
            }
            loaded = true
            model.outbox.read(rows)
            if seen, let newest = rows.first, model.shows(spot.id) {
                await model.viewed(spot.id, newest.id)
                _ = try? await model.ask("seen", ["message": newest.id], in: spot.id)
            }
        } while again
        reading = false
        // What is missing between the rows on screen comes without being scrolled to.
        if floor > 0, !beyond, let oldest = rows.last, milliseconds(oldest) < floor { Task { await askOlder(model) } }
    }

    private func milliseconds(_ row: Message) -> Int { Int((row.at.timeIntervalSince1970 * 1000).rounded()) }

    /// The oldest row is on screen: more of the saved ones, else the server's.
    func reachedTop(_ model: Model) async {
        if more {
            count += 80
            await read(model, seen: false)
            return
        }
        await askOlder(model)
    }

    /// Asks the server for what comes before the newest messages that are here without a hole.
    private func askOlder(_ model: Model) async {
        guard loaded, !fetching, !complete || floor > 0, model.online, let oldest = rows.last, askedAt != "\(oldest.id):\(floor)" else { return }
        askedAt = "\(oldest.id):\(floor)"
        let shown = floor > 0 ? floor : Int(oldest.at.timeIntervalSince1970 * 1000)
        guard var state = (try? await model.ask("older", ["shown_ms": shown], in: spot.id))?.number("state") else { askedAt = nil; return }
        fetching = state == 1
        // The core gives up after 30 seconds, and its word is waited for.
        for _ in 0..<80 where state == 1 {
            try? await Task.sleep(nanoseconds: 500_000_000)
            state = (try? await model.ask("older_state", in: spot.id))?.number("state") ?? 4
        }
        fetching = false
        complete = state == 3
        // Without an answer the same place is asked about again.
        if ![2, 3, 5].contains(state) { askedAt = nil }
        if state == 2 || state == 5 { count += 60 }
        await read(model, seen: false)
    }

    /// Reads with what was just changed, after a reading that is under way.
    private func readNow(_ model: Model) async {
        while reading { try? await Task.sleep(nanoseconds: 50_000_000) }
        await read(model, seen: false)
    }

    /// Reads back until this message is among the rows, and fetches it first when it is not saved. False when it
    /// cannot be had.
    func find(_ id: String, _ model: Model) async -> Bool {
        if rows.contains(where: { $0.id == id }) { return true }
        let saved = (try? await model.ask("from", ["message": id, "limit": 1], in: spot.id))?.rows("rows") ?? []
        if saved.isEmpty {
            var state = (try? await model.ask("find", ["message": id], in: spot.id))?.number("state") ?? 2
            if state == 0 { Toast.say("Loading message…") }
            for _ in 0..<200 where state == 0 {
                try? await Task.sleep(nanoseconds: 200_000_000)
                state = (try? await model.ask("found", ["message": id], in: spot.id))?.number("state") ?? 2
            }
            guard state == 1 else { return false }
        }
        beyond = true
        await readNow(model)
        while !rows.contains(where: { $0.id == id }) {
            guard more, count < 6000 else { return false }
            count += 400
            await readNow(model)
        }
        return true
    }

    func line(of id: String) -> String? { lines.first { $0.ids.contains(id) }?.id }
    func message(_ id: String) -> Message? { rows.first { $0.id == id } }

    static func lines(_ rows: [Message], firstUnread: String?) -> [Line] {
        PhotoRuns.lines(rows, firstUnread: firstUnread)
    }
}
