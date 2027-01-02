import SwiftUI

/// What one open chat holds.
@MainActor final class Conversation: ObservableObject {
    let spot: Spot
    @Published private(set) var rows: [Message] = [] {
        didSet {
            head = rows.first(where: { !$0.event })?.thread == spot.id ? ReadVisibility.head(rows) : nil
        }
    }
    private var head: ReadVisibility.Head?
    /// Newest first, as the rows.
    @Published private(set) var lines: [Line] = []
    @Published private(set) var info: Info?
    @Published private(set) var loaded = false
    @Published private(set) var fetching = false
    @Published private(set) var historyUnavailable = false
    @Published private(set) var readFailed = false
    private var restoredSession: Int?
    /// The message just jumped to.
    @Published var marked: String?
    /// Whose reactions are looked at.
    @Published var people: Message?
    @Published var sender: Person?
    @Published var editingContact = false
    @Published private(set) var theme: Int?
    @Published private(set) var color: Int?
    @Published private(set) var emoji: String?
    private var complete = false
    /// Continue the saved snapshot instead of reading every preceding page again.
    private var savedCursor: String?
    private var paging = false
    /// A completed network comparison waits only for a local append already in flight.
    private var comparisonWaiter: CheckedContinuation<Void, Never>?
    private var pendingEdge: (id: String, revision: UUID)?
    private var liveRevision = UUID()
    private var count = Spot.pageSize
    private var reading = false, again = false
    private var askedAt: String?
    /// When the newest messages start that are here without a hole, in milliseconds, or 0.
    private var floor = 0
    /// A saved window is separate from the live head, even when its newest row is on screen.
    private struct Window: Equatable {
        let anchor: String
        let rows: [Message]
        let older, newer: Bool
        var gap: Gap? = nil
    }
    struct Gap: Hashable {
        let anchor: String
        let top, at, bottom: Int
    }
    @Published private var window: Window?
    @Published private(set) var failedGap: Gap?
    var gap: Gap? { window?.gap }
    private var navigation = UUID()
    var inHistory: Bool { window != nil }
    var olderAnchor: String? { window?.older == true ? rows.last?.id : nil }
    var newerAnchor: String? { window?.newer == true ? rows.first?.id : nil }
    private var firstUnread: String?
    private var readVisibility = ReadVisibility()
    private var readReceipt: Task<Void, Never>?
    private var attemptedRead: ReadVisibility.Head?

    init(_ spot: Spot) { self.spot = spot }

    var kind: Int? { info?.sendKind }
    var canReply: Bool { (kind == 1 || kind == 2) && info?.held == false && info?.blocked == false }

    /// Recheck the full message in the destination chat. A saved gallery entry can go stale.
    func mediaReply(_ id: String) -> Message? {
        guard canReply, let row = message(id), row.thread == spot.id, row.kind.pictured,
              !row.unsent, !row.event else { return nil }
        return row
    }
    var readHead: ReadVisibility.Head? {
        // Reuse the validated reaction snapshot as the viewport moves.
        inHistory ? nil : head
    }

    /// Reads what is saved now. One that comes while another runs is run after it.
    func read(_ model: Model, seen: Bool = true) async {
        guard readVisibility.bind(readScope(model)) else { return }
        guard !reading else { again = true; return }
        reading = true
        liveRevision = UUID()
        repeat {
            again = false
            let revision = navigation
            guard readVisibility.bind(readScope(model)) else { break }
            if !loaded { firstUnread = spot.firstUnread ?? model.chats.first { $0.id == spot.id }?.firstUnread }
            if let row = try? await model.ask("info", in: spot.id) {
                let fresh = Info(row)
                if fresh != info { info = fresh }
                let look = row.row("look")
                let named = model.serverTheme(look?["theme"] as? Int, in: spot.id)
                if named != theme { theme = named }
                if let look {
                    let nextColor = look["color"] as? Int, nextEmoji = look.words("emoji")
                    if nextColor != color { color = nextColor }
                    if nextEmoji != emoji { emoji = nextEmoji }
                }
            }
            guard readVisibility.owner == readScope(model), revision == navigation else { continue }
            if let anchor = window?.anchor {
                let fresh = await history(anchor, model, revision)
                guard current(model, revision) else { continue }
                if let fresh { display(fresh); continue }
                // The anchor may have expired or been removed. Never retain a stale snapshot.
                display(Window(anchor: anchor, rows: [], older: false, newer: false))
                continue
            }
            // Its pinned messages that are not saved here are fetched.
            if !loaded { _ = try? await model.ask("pins", in: spot.id) }
            // Do not briefly show the live head or acknowledge it before positioning a long unread chat.
            if !loaded, let boundary = spot.firstUnread, spot.jump == boundary,
               let page = await history(boundary, model, revision) {
                guard current(model, revision) else { continue }
                display(page)
                if !loaded { loaded = true }
                continue
            }
            guard current(model, revision) else { continue }
            guard let page = await savedMessages(model, keeping: count, revision: revision) else {
                if current(model, revision) && !model.hidden { readFailed = true }
                continue
            }
            guard current(model, revision) else { continue }
            let edge = (try? await model.ask("edges", in: spot.id))?.number("from_ms") ?? 0
            guard current(model, revision) else { continue }
            if readFailed { readFailed = false }
            savedCursor = page.cursor
            floor = edge
            var fresh = page.rows
            if floor > 0, model.online {
                // Nothing that is on screen goes away when a message comes that leaves a hole before it.
                let start = min(floor, loaded ? rows.last.map(milliseconds) ?? floor : floor)
                fresh = fresh.filter { milliseconds($0) >= start }
                if fresh.count < page.rows.count { savedCursor = nil }
            }
            if fresh != rows {
                rows = fresh
                lines = Self.lines(rows, firstUnread: firstUnread)
            }
            if !loaded { loaded = true }
            model.outbox.read(rows)
            if seen { reportVisibleRead(model) }
        } while again && !Task.isCancelled
        reading = false
        // A new SwiftUI revision can arrive while the cancelled read is still unwinding.
        if again { Task { await read(model) }; return }
        await resumePaging(model)
        // What is missing between the rows on screen comes without being scrolled to.
        if floor > 0, !inHistory, let oldest = rows.last, milliseconds(oldest) < floor { Task { await askOlder(model) } }
    }

    /// Only the actual chat screen supplies a presentation. Saved previews and media lists do not.
    func readPresentation(_ context: ReadVisibility.Context, generation: Int, _ model: Model) {
        _ = readVisibility.bind(readScope(model))
        readVisibility.context = context
        readVisibility.layoutGeneration = generation
        reportVisibleRead(model)
    }

    func readLayout(_ layout: ReadVisibility.Layout, _ model: Model) {
        guard layout.generation == readVisibility.layoutGeneration else { return }
        readVisibility.layout = layout
        reportVisibleRead(model)
    }

    private func readScope(_ model: Model) -> ReadVisibility.Scope? {
        guard model.isCurrentAccount(model.accountGeneration) else { return nil }
        return .init(account: model.account, inbox: model.inbox, generation: model.accountGeneration)
    }

    private func canRead(_ head: ReadVisibility.Head, _ model: Model) -> Bool {
        !Task.isCancelled && !inHistory && readHead == head && model.shows(spot.id) && !model.hidden
            && readVisibility.allows(head, current: readScope(model))
    }

    private func reportVisibleRead(_ model: Model) {
        guard let head = readHead, canRead(head, model) else {
            readReceipt?.cancel()
            readReceipt = nil
            attemptedRead = nil
            return
        }
        guard attemptedRead != head else { return }
        readReceipt?.cancel()
        attemptedRead = head
        readReceipt = Task { [weak self] in
            guard let self, self.canRead(head, model) else { return }
            await model.viewed(self.spot.id, head.id, allowed: { self.canRead(head, model) })
            // Viewing can await the bridge; a lock, account switch, scroll or cover may have happened.
            guard self.canRead(head, model) else { return }
            _ = try? await model.ask("seen", ["message": head.id], in: self.spot.id)
        }
    }

    private func milliseconds(_ row: Message) -> Int { Int((row.at.timeIntervalSince1970 * 1000).rounded()) }

    // A regular fetch is anchored to the current tail. Only the opening comparison
    // (which uses Int.max and has no requested edge) can run beside a saved page.
    private var canContinueSaved: Bool { !fetching || (askedAt == nil && savedCursor != nil) }

    /// Read one adjoining saved page. A row callback is only valid for the edge it saw.
    func reachedTop(_ model: Model, after boundary: String? = nil) async {
        guard loaded, !inHistory, !paging, !model.hidden, model.shows(spot.id),
              !Task.isCancelled, readVisibility.owner != nil, readVisibility.owner == readScope(model),
              boundary == nil || boundary == rows.last?.id else { return }
        // The last row may appear during a live refresh or the initial encrypted
        // range comparison. SwiftUI won't call onAppear again for a stationary row.
        if reading || !canContinueSaved {
            if let boundary, !fetching || askedAt == nil { pendingEdge = (boundary, navigation) }
            return
        }
        if let cursor = savedCursor {
            paging = true
            defer {
                paging = false
                comparisonWaiter?.resume()
                comparisonWaiter = nil
            }
            let revision = navigation, live = liveRevision
            let page = await model.messagePage(spot.id, cursor: cursor, limit: 80)
            guard current(model, revision), live == liveRevision, !inHistory,
                  !model.hidden, model.shows(spot.id) else { return }
            guard let page, page.cursor != cursor, page.cursor == nil || !page.rows.isEmpty else {
                // An expired or removed cursor anchor needs a new snapshot. A failed
                // continuation is never evidence that the server has no older messages.
                await read(model, seen: false)
                return
            }
            let previous = rows.last?.id
            if appendSaved(page.rows, cursor: page.cursor, model), savedCursor == nil, previous == rows.last?.id {
                // Expiry or a history gap can hide a whole cached page. No new row
                // would appear to ask for the server's next page.
                if fetching, let previous { pendingEdge = (previous, navigation) }
                else { await askOlder(model) }
            }
            return
        }
        await askOlder(model)
    }

    private func resumePaging(_ model: Model) async {
        guard !reading, !paging, let pendingEdge, canContinueSaved else { return }
        self.pendingEdge = nil
        guard current(model, pendingEdge.revision), !readFailed, !historyUnavailable || savedCursor != nil else { return }
        await reachedTop(model, after: pendingEdge.id)
    }

    /// Refreshes still recheck the displayed range, including edits and expiry far from its head.
    private func savedMessages(_ model: Model, keeping count: Int, revision: UUID) async -> (rows: [Message], cursor: String?)? {
        var fresh: [Message] = [], cursor: String?
        var ids = Set<String>(), cursors = Set<String>()
        repeat {
            guard current(model, revision),
                  let page = await model.messagePage(spot.id, cursor: cursor, limit: min(100, max(20, count - fresh.count))),
                  current(model, revision) else { return nil }
            fresh += page.rows.filter { ids.insert($0.id).inserted }
            cursor = page.cursor
            if let cursor, page.rows.isEmpty || !cursors.insert(cursor).inserted { return nil }
        } while cursor != nil && fresh.count < count
        return (fresh, cursor)
    }

    @discardableResult private func appendSaved(_ saved: [Message], cursor: String?, _ model: Model) -> Bool {
        var known = Set(rows.map(\.id))
        guard saved.allSatisfy({ $0.thread == spot.id && !$0.id.isEmpty && known.insert($0.id).inserted }) else {
            if !readFailed { readFailed = true }
            return false
        }
        var fresh = saved
        savedCursor = cursor
        if floor > 0, model.online {
            fresh = fresh.filter { milliseconds($0) >= floor }
            if fresh.count < saved.count { savedCursor = nil }
        }
        if !fresh.isEmpty {
            let updated = PhotoRuns.extending(lines, rows: rows, with: fresh, firstUnread: firstUnread)
            rows += fresh
            count = max(count, rows.count)
            lines = updated
            model.outbox.read(rows)
        }
        if readFailed { readFailed = false }
        return true
    }

    /// Empty chats have no row to trigger reachedTop. For a chat with rows, Int.max
    /// tells the shared connector to check the saved stretch without paging further.
    func openRestoredHistory(_ model: Model, session: Int, retry: Bool = false) async {
        guard (info?.encrypted ?? spot.encrypted), loaded, !inHistory, !fetching, !retry || !paging, model.online,
              model.session == session, model.shows(spot.id), !model.hidden, !Task.isCancelled,
              readVisibility.owner != nil, readVisibility.owner == readScope(model),
              retry || restoredSession != session else { return }
        restoredSession = session
        askedAt = nil
        complete = false
        await askOlder(model, opening: !retry && !rows.isEmpty)
        if Task.isCancelled { restoredSession = nil }
        await resumePaging(model)
    }

    /// Asks the server for what comes before the newest messages that are here without a hole.
    private func askOlder(_ model: Model, opening: Bool = false) async {
        guard !inHistory, loaded, !fetching, !complete || floor > 0, model.online,
              let session = model.session, readVisibility.owner != nil, readVisibility.owner == readScope(model),
              model.shows(spot.id), !model.hidden, !Task.isCancelled else { return }
        let boundary = "\(rows.last?.id ?? ""):\(floor)"
        guard opening || askedAt != boundary else { return }
        if !opening { askedAt = boundary }
        let shown = opening ? Int.max : floor > 0 ? floor : rows.last.map(milliseconds) ?? 0
        let revision = navigation
        fetching = true
        historyUnavailable = false
        defer { fetching = false }
        func active() -> Bool {
            current(model, revision) && !inHistory && model.online && model.session == session &&
                readVisibility.owner == readScope(model) && model.shows(spot.id) && !model.hidden
        }
        var state = (try? await model.ask("older", ["shown_ms": shown], in: spot.id))?.number("state") ?? 4
        guard active() else { askedAt = nil; return }
        if opening && state == 5 {
            // Stored can also mean a background comparison was queued. Observe it
            // without issuing a second page request or advancing the scroll boundary.
            state = (try? await model.ask("older_state", in: spot.id))?.number("state") ?? 4
            guard active(), state != 5 else { return }
        }
        // The core gives up after 30 seconds, and its word is waited for.
        for poll in 0..<80 where state == 1 {
            do { try await Task.sleep(nanoseconds: poll < 4 ? 100_000_000 : 500_000_000) }
            catch { askedAt = nil; return }
            guard active() else { askedAt = nil; return }
            state = (try? await model.ask("older_state", in: spot.id))?.number("state") ?? 4
            guard active() else { askedAt = nil; return }
        }
        // Without an answer the same place is asked about again.
        if ![2, 3, 5].contains(state) { askedAt = nil; historyUnavailable = true; return }
        // Reading an existing saved cursor is independent of the initial encrypted
        // comparison. Let that read finish before refreshing the newly imported range,
        // so the refresh includes the page the user just scrolled to.
        if opening && paging {
            await withCheckedContinuation { comparisonWaiter = $0 }
            guard active() else { askedAt = nil; return }
        }
        let live = liveRevision
        if !opening, floor == 0, !reading, let anchor = rows.last?.id, let account = model.account,
           let page = try? await model.ask("from", ["message": anchor, "limit": 81], in: spot.id),
           active(), live == liveRevision, let saved = page["rows"] as? [Row], saved.first?.text("id") == anchor {
            var ids = Set<String>()
            if saved.allSatisfy({ $0.text("thread") == spot.id && !$0.text("id").isEmpty && ids.insert($0.text("id")).inserted }) {
                // A new snapshot is essential: imported rows are newer than the old
                // cursor's insertion ceiling even though their timestamps are older.
                if appendSaved(saved.dropFirst().map { Message($0, me: account) }, cursor: page.words("cursor"), model) {
                    complete = state == 3
                    return
                }
            }
        }
        guard active() else { askedAt = nil; return }
        if !opening { count = max(count, rows.count + 80) }
        await read(model, seen: false)
        guard active(), !reading, !readFailed else { askedAt = nil; return }
        complete = state == 3
    }

    private func current(_ model: Model, _ revision: UUID) -> Bool {
        !Task.isCancelled && revision == navigation && readVisibility.owner != nil && readVisibility.owner == readScope(model)
    }

    /// Both pages are newest first. Rust binds the newer cursor to this chat and the same snapshot.
    private func history(_ id: String, _ model: Model, _ revision: UUID) async -> Window? {
        guard current(model, revision), let account = model.account,
              let page = try? await model.ask("from", ["message": id, "limit": 41], in: spot.id),
              current(model, revision), page.rows("rows").first?.text("id") == id else { return nil }
        var saved = page.rows("rows"), newer = false
        if let cursor = page.words("newer") {
            guard let next = try? await model.ask("newer", ["cursor": cursor, "limit": 40], in: spot.id),
                  current(model, revision), let neighbors = next["rows"] as? [Row] else { return nil }
            saved = neighbors + saved
            newer = next.words("newer") != nil
        }
        var ids = Set<String>()
        guard saved.allSatisfy({ $0.text("thread") == spot.id && !$0.text("id").isEmpty && ids.insert($0.text("id")).inserted }) else { return nil }
        var messages = saved.map { Message($0, me: account) }
        var older = page.words("cursor") != nil
        var gap: Gap?
        if model.online, !spot.encrypted, let target = messages.first(where: { $0.id == id }), milliseconds(target) > 0 {
            let at = milliseconds(target)
            guard let edges = try? await model.ask("edges", ["at_ms": at], in: spot.id), current(model, revision) else { return nil }
            let low = edges.number("from_ms"), high = edges.number("to_ms")
            // Two separately saved stretches can be adjacent in SQLite despite missing messages.
            guard low <= at, high == 0 || high >= at else { return nil }
            // Ask through a missing edge even if the exact boundary row was removed.
            let top = older ? messages.last.map(milliseconds) ?? at : 0
            let bottom = newer ? messages.first.map(milliseconds) ?? at : Int.max
            messages.removeAll { milliseconds($0) < low || (high > 0 && milliseconds($0) > high) }
            let needOlder = low > 0 && top <= low, needNewer = high > 0 && bottom >= high
            if needOlder { older = false }
            if needNewer { newer = false }
            if needOlder || needNewer { gap = Gap(anchor: id, top: needOlder ? low : top, at: at, bottom: needNewer ? high : bottom) }
        }
        return Window(anchor: id, rows: messages, older: older, newer: newer, gap: gap)
    }

    /// A bridge request fetches one range. Poll that request, then rebuild from the same anchor.
    /// A changed gap starts the next page through the view's task. Never spin on an unchanged one.
    func fill(_ gap: Gap, _ model: Model) async {
        let revision = navigation
        func active() -> Bool {
            current(model, revision) && self.gap == gap && model.online && !model.hidden && model.shows(spot.id)
        }
        guard active() else { return }
        failedGap = nil
        var fields = ["top_ms": gap.top, "at_ms": gap.at, "bottom_ms": gap.bottom]
        for _ in 0..<80 {
            guard active() else { return }
            let answer = try? await model.ask("around", fields, in: spot.id)
            guard active() else { return }
            switch answer?.number("state") {
            case 1:
                fields = ["top_ms": 0, "at_ms": 0, "bottom_ms": 0]
                do { try await Task.sleep(nanoseconds: 500_000_000) } catch { return }
            case 2, 3, 5:
                let fresh = await history(gap.anchor, model, revision)
                guard active() else { return }
                if let fresh { display(fresh) }
                if self.gap == gap { failedGap = gap }
                return
            default: failedGap = gap; return
            }
        }
        if active() { failedGap = gap }
    }

    private func display(_ page: Window) {
        if readFailed { readFailed = false }
        if page.gap != window?.gap { failedGap = nil }
        if window != page { window = page }
        if rows != page.rows {
            rows = page.rows
            lines = Self.lines(rows, firstUnread: firstUnread)
        }
        readReceipt?.cancel()
        attemptedRead = nil
    }

    /// Jump directly to the selected message, independent of how many newer rows are saved.
    func find(_ id: String, _ model: Model, moveWindow: Bool = false) async -> Bool {
        guard !id.isEmpty, readVisibility.bind(readScope(model)), !model.hidden else { return false }
        navigation = UUID()
        let revision = navigation
        if !moveWindow && rows.contains(where: { $0.id == id }) { return true }
        var page = await history(id, model, revision)
        if page == nil {
            guard current(model, revision), !model.hidden, model.online, !spot.encrypted, !moveWindow else { return false }
            var state = (try? await model.ask("find", ["message": id], in: spot.id))?.number("state") ?? 2
            if state == 0 { Toast.say("Loading message…") }
            for _ in 0..<200 where state == 0 {
                do { try await Task.sleep(nanoseconds: 200_000_000) } catch { return false }
                guard current(model, revision), !model.hidden else { return false }
                state = (try? await model.ask("found", ["message": id], in: spot.id))?.number("state") ?? 2
            }
            guard state == 1 else { return false }
            page = await history(id, model, revision)
        }
        guard let page, current(model, revision), !model.hidden else { return false }
        display(page)
        return current(model, revision)
    }

    func latest(_ model: Model) async -> Bool {
        navigation = UUID()
        let revision = navigation
        guard inHistory else { return true }
        guard current(model, revision), let page = await model.messagePage(spot.id),
              current(model, revision), !model.hidden else { return false }
        let edge = (try? await model.ask("edges", in: spot.id))?.number("from_ms") ?? 0
        guard current(model, revision), !model.hidden else { return false }
        liveRevision = UUID()
        count = Spot.pageSize; floor = edge; askedAt = nil; complete = false
        if readFailed { readFailed = false }
        rows = edge > 0 && model.online ? page.rows.filter { milliseconds($0) >= edge } : page.rows
        savedCursor = rows.count == page.rows.count ? page.cursor : nil
        lines = Self.lines(rows, firstUnread: firstUnread)
        window = nil
        failedGap = nil
        model.outbox.read(rows)
        return true
    }

    func line(of id: String) -> String? { lines.first { $0.ids.contains(id) }?.id }
    func message(_ id: String) -> Message? { rows.first { $0.id == id } }

    static func lines(_ rows: [Message], firstUnread: String?) -> [Line] {
        PhotoRuns.lines(rows, firstUnread: firstUnread)
    }
}
