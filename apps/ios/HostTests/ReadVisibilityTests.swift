import Foundation

/// Runs the production visibility policy, Conversation refresh path and receipt tasks with generated rows.
@main @MainActor enum ReadVisibilityTests {
    private static var checks = 0
    private static let viewport = CGSize(width: 360, height: 640)
    private static let room = "generated-room"
    private static let shown = ReadVisibility.Context(presented: true, foreground: true, unlocked: true, shown: true)

    private static func expect(_ value: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1
        precondition(value(), "ReadVisibilityTests.swift:\(line): \(why)")
    }

    private static func message(_ id: String, event: Bool = false, reactions: String? = nil, fields: Row = [:]) -> Message {
        var row: Row = ["id": id, "thread": room, "sender": "generated-peer", "kind": "Text", "body": "Generated \(id)",
                        "at": 1_800_000_000_000.0, "event": event]
        if let reactions { row["reactions"] = reactions }
        row.merge(fields) { _, new in new }
        return Message(row, me: "generated-owner")
    }

    private static func layout(_ head: ReadVisibility.Head?, y: CGFloat = 6, generation: Int = 1,
                               endY: CGFloat = 0, height: CGFloat = 100) -> ReadVisibility.Layout {
        var frames: [ReadVisibility.Target: CGRect] = [.end: CGRect(x: 0, y: endY, width: 360, height: 6)]
        if let head { frames[.head(head)] = CGRect(x: 10, y: y, width: 340, height: height) }
        return .init(generation: generation, viewport: viewport, frames: frames)
    }

    private static func scope(_ model: Model) -> ReadVisibility.Scope? {
        .init(account: model.account, inbox: model.inbox, generation: model.accountGeneration)
    }

    private static func settle() async { for _ in 0..<60 { await Task.yield() } }

    static func main() async {
        geometry()
        policy()
        heads()
        deliveryDetails()
        await unreadOpening()
        await initialOpen()
        await arrivalWhileUp()
        await refreshedNews()
        await pendingQueueAndTallRows()
        await reactivation()
        await previewsAndJumps()
        await accountBoundaries()
        await accountChangesDuringLoad()
        await lateReceipt()
        await groupedPhotos()
        await galleryReplies()
        await historyWindow()
        await onlineHistory()
        await recovery()
        await restoredChats()
        presence()
        await retryMessages()
        print("Read visibility: \(checks) regression checks passed")
    }

    private static func geometry() {
        expect(!ReadVisibility.visibleEnd(nil, viewport: viewport), "unmeasured rows are not visible")
        expect(ReadVisibility.visibleEnd(CGRect(x: 10, y: 0, width: 340, height: 100), viewport: viewport), "the reading end at the viewport edge counts")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 10, y: -0.01, width: 340, height: 100), viewport: viewport), "a clipped reading end remains unread")
        expect(ReadVisibility.visibleEnd(CGRect(x: 10, y: 639.9, width: 340, height: 100), viewport: viewport), "a subpixel visible reading end counts")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 10, y: 640, width: 340, height: 100), viewport: viewport), "a row just outside the opposite edge is not visible")
        expect(ReadVisibility.visibleEnd(CGRect(x: 10, y: 6, width: 340, height: 2_000), viewport: viewport), "a tall message can be read when its reading end is visible")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 360, y: 6, width: 340, height: 100), viewport: viewport), "a horizontally absent row is not visible")
        expect(!ReadVisibility.visibleEnd(CGRect(x: -340, y: 6, width: 340, height: 100), viewport: viewport), "touching the horizontal edge without pixels does not count")
        expect(!ReadVisibility.visibleEnd(.zero, viewport: viewport), "an empty layout is not visible")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 0, y: 0, width: 1, height: 1), viewport: .zero), "a missing viewport is not visible")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 0, y: CGFloat.nan, width: 10, height: 10), viewport: viewport), "invalid geometry cannot mark read")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 0, y: 0, width: 10, height: 10), viewport: CGSize(width: 10, height: CGFloat.infinity)), "infinite viewports cannot mark read")
        expect(!ReadVisibility.visibleEnd(CGRect(x: 0, y: 500, width: 340, height: 100), viewport: CGSize(width: 360, height: 300)), "a keyboard or smaller viewport can hide the newest row")
    }

    private static func policy() {
        let model = Model(), head = ReadVisibility.Head(id: "head")
        var state = ReadVisibility()
        expect(!state.allows(head, current: scope(model)), "default state cannot send receipts")
        expect(state.bind(scope(model)), "an open chat binds its original scope")
        state.context = shown
        state.layoutGeneration = 1
        state.layout = layout(head)
        expect(state.allows(head, current: scope(model)), "an eligible measured row can be read")
        expect(state.layout.atEnd, "the measured marker tracks the scroll end")
        let gates: [WritableKeyPath<ReadVisibility.Context, Bool>] = [\.presented, \.foreground, \.unlocked, \.shown]
        for gate in gates {
            state.context = shown
            state.context[keyPath: gate] = false
            expect(!state.allows(head, current: scope(model)), "every presentation permission is required")
        }
        for gate in [\ReadVisibility.Context.covered, \.preview, \.jumping] {
            state.context = shown
            state.context[keyPath: gate] = true
            expect(!state.allows(head, current: scope(model)), "covers, previews and jumps each suppress read")
        }
        state.context = shown
        state.layoutGeneration = 2
        expect(!state.allows(head, current: scope(model)), "reactivation requires a fresh geometry generation")
        state.layout = layout(head, generation: 2)
        expect(state.allows(head, current: scope(model)), "fresh reactivation geometry restores eligibility")
        expect(!state.allows(.init(id: "new-head"), current: scope(model)), "old row geometry never proves visibility of a new head")
        model.accountGeneration += 1
        expect(!state.bind(scope(model)), "the same account reopened in another generation is another owner")
        expect(!state.allows(head, current: scope(model)), "an old view cannot read for a reopened account")
        model.account = nil
        expect(!state.allows(head, current: scope(model)), "sign-out always disables reads")
        expect(ReadVisibility.Scope(account: "", inbox: "generated", generation: 0) == nil, "an empty account cannot bind")
        expect(ReadVisibility.Scope(account: "generated", inbox: "", generation: 0) == nil, "an unopened inbox cannot bind")
        var pending = layout(head, y: 700)
        expect(pending.atEnd && !pending.shows(.head(head)), "the bottom marker does not prove the received head is visible behind a long pending queue")
        pending.frames.removeValue(forKey: .head(head))
        expect(!pending.shows(.head(head)), "a lazy row leaving the measured tree removes its visibility")
    }

    private static func heads() {
        expect(ReadVisibility.head([]) == nil, "empty history has no receipt head")
        expect(ReadVisibility.head([message("event", event: true)]) == nil, "event-only history does not mark read")
        let rows = [message("event", event: true), message("new"), message("old")]
        let head = ReadVisibility.head(rows)!
        expect(head.id == "new", "the newest non-event row carries the watermark")
        expect(ReadVisibility.head([message("another-event", event: true)] + Array(rows.dropFirst())) != head, "new events require fresh visibility")
        expect(ReadVisibility.head([rows[0], message("new", reactions: "new-reaction"), rows[2]]) != head, "a reaction invalidates the old visibility token")
        expect(ReadVisibility.head([rows[0], message("new", fields: ["seen": true]), rows[2]]) == head, "read status updates do not create receipt loops")
    }

    private static func deliveryDetails() {
        func outgoing(_ details: Row) -> Message {
            message("mine", fields: details.merging(["sender": "generated-owner"]) { _, owner in owner })
        }
        expect(message("peer").delivery == nil, "incoming messages have no outgoing status")
        expect(outgoing([:]).delivery == "Sent", "own message without a receipt")
        expect(outgoing(["delivered": true]).delivery == "Delivered", "delivery can be shown on an older row")
        expect(outgoing(["delivered": true, "seen": true]).delivery == "Seen", "seen takes precedence")
        expect(outgoing(["seen": true, "unsent": true]).delivery == nil, "no delivery for removed messages")
        expect(outgoing(["event": true]).delivery == nil, "no delivery for events")
        let group = outgoing(["seen": true, "seen_by": "Seen by everyone", "more_readers": 4,
                              "readers": [["id": "1", "name": "Sam"], ["id": "2"], ["id": "3", "name": "Alex"]]])
        expect(group.delivery == "Seen by everyone" && group.spoken.hasSuffix("Seen by everyone"), "per-message group status is spoken")
        expect(group.readers.map(\.id) == ["1", "2", "3"] && group.moreReaders == 4, "retain the reader overflow")
        expect(group.readerLabel { $0.name ?? "" } == "Seen by Sam, Alex and 5 more", "count unknown and overflow readers")
        expect(group.readerLabel { $0.name ?? "Pat" } == "Seen by Sam, Pat, Alex and 4 more", "member fallback fills the missing name")
    }

    private static func unreadOpening() async {
        func summary(_ count: Int, first: String = "boundary") -> Chat {
            Chat(["id": room, "unread": count, "first_unread": first, "marked": true], me: "generated-owner")
        }
        expect(summary(0).unread && summary(0).listSpot.firstUnread == nil, "a manual unread flag has no message boundary")
        expect(summary(Spot.pageSize).listSpot.jump == nil, "one page opens at the live end")
        expect(summary(500, first: "").listSpot.jump == nil, "a server count alone does not trigger a jump")
        let list = summary(Spot.pageSize + 1)
        expect(list.spot.jump == nil && list.listSpot.jump == "boundary", "direct opens and list opens have different targets")
        let model = Model(), chat = Conversation(list.listSpot)
        model.saved = [message("head")]
        var liveReads = 0
        model.beforeMessages = { liveReads += 1 }
        model.answer = { op, _ in
            if op == "from" { return ["rows": [["id": "boundary", "thread": room, "sender": "peer"]], "newer": "more"] }
            if op == "newer" { return ["rows": [["id": "next", "thread": room, "sender": "peer"]], "newer": "again"] }
            return [:]
        }
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        expect(chat.loaded && liveReads == 0 && chat.inHistory, "never present the live head before a long backlog")
        expect(chat.lines.last?.unread == true && chat.newerAnchor == "next", "divider preserved outside the current main list")
        chat.readLayout(layout(.init(id: "head")), model)
        await chat.read(model)
        await settle()
        expect(model.receipts.isEmpty && chat.readHead == nil, "the unread window cannot read the latest message")
        let latest = await chat.latest(model)
        expect(latest && liveReads == 1 && chat.readHead?.id == "head", "jump to latest exits the backlog")
        let missing = Conversation(list.listSpot)
        model.answer = nil
        await missing.read(model)
        expect(missing.loaded && !missing.inHistory && missing.rows.first?.id == "head", "removed boundary falls back to current messages")
        let short = Conversation(summary(1, first: "head").listSpot)
        await short.read(model)
        expect(!short.inHistory && short.lines.first?.unread == true, "short backlog retains the divider in a live chat")
    }

    private static func initialOpen() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("head"), message("older")]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        await settle()
        expect(chat.loaded && chat.rows.count == 2, "the actual conversation loads its synthetic page")
        expect(model.receipts.isEmpty, "opening and loading do not mark unmeasured content read")
        chat.readLayout(layout(nil), model)
        await settle()
        expect(model.receipts.isEmpty, "a visible bottom sentinel alone sends no receipt")
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.map(\.operation) == ["viewed", "opened", "seen"], "a measured initial head issues the existing viewed/opened/expiry operations")
        expect(Set(model.receipts.map(\.message)) == ["head"], "every automatic mark names the visible head")
        await chat.read(model)
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.count == 3, "unchanged refreshes and layouts do not repeat the receipt")
    }

    private static func arrivalWhileUp() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("old-head")]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        let old = chat.readHead!
        chat.readLayout(layout(old, y: -500, endY: -506), model)
        model.saved.insert(message("arrived"), at: 0)
        await chat.read(model)
        await settle()
        expect(model.receipts.isEmpty, "arrival while scrolled up stays unread")
        chat.readLayout(layout(old), model)
        await settle()
        expect(model.receipts.isEmpty, "a late layout for the former head cannot acknowledge an arrival")
        chat.readLayout(layout(chat.readHead, y: -30, endY: -36), model)
        await settle()
        expect(model.receipts.isEmpty, "a partially clipped newest end stays unread")
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.map(\.message) == ["arrived", "arrived", "arrived"], "scrolling back to the real newest end reads the arrival")
    }

    private static func pendingQueueAndTallRows() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("received")]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        chat.readLayout(layout(chat.readHead, y: 900), model)
        await settle()
        expect(model.receipts.isEmpty, "a long pending queue hides received history even at the list's bottom")
        chat.readLayout(layout(chat.readHead, y: 4, endY: -200, height: 2_000), model)
        await settle()
        expect(model.receipts.count == 3, "the visible reading end of a tall received row is sufficient, independently of the end sentinel")
    }

    private static func refreshedNews() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("head")]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        let old = chat.readHead!
        chat.readLayout(layout(old), model)
        await settle()
        expect(model.receipts.count == 3, "the original head is read once")
        model.saved = [message("head", reactions: "generated-new-reaction")]
        await chat.read(model)
        chat.readLayout(layout(old), model)
        await settle()
        expect(model.receipts.count == 3, "same-ID reaction changes require the current layout token")
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.count == 6, "visible reaction news can clear new unread activity without another message ID")
        model.saved = [message("head", reactions: "generated-new-reaction", fields: ["seen": true])]
        await chat.read(model)
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.count == 6, "saving the read status does not schedule another receipt")
    }

    private static func reactivation() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("background-arrival")]
        var background = shown
        background.foreground = false
        model.foreground = false
        chat.readPresentation(background, generation: 1, model)
        await chat.read(model)
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.isEmpty, "a background refresh does not read a laid-out message")
        model.foreground = true
        chat.readPresentation(shown, generation: 2, model)
        chat.readLayout(layout(chat.readHead, generation: 1), model)
        await settle()
        expect(model.receipts.isEmpty, "activation rejects an old layout until current geometry arrives")
        chat.readLayout(layout(chat.readHead, y: -300, generation: 2), model)
        await settle()
        expect(model.receipts.isEmpty, "reactivation while scrolled up preserves unread")
        chat.readLayout(layout(chat.readHead, generation: 2), model)
        await settle()
        expect(model.receipts.count == 3, "reactivation reads a currently visible head without needing a new message")
        var locked = shown
        locked.unlocked = false
        model.hidden = true
        chat.readPresentation(locked, generation: 3, model)
        model.saved.insert(message("locked-arrival"), at: 0)
        await chat.read(model)
        chat.readLayout(layout(chat.readHead, generation: 3), model)
        await settle()
        expect(model.receipts.count == 3, "arrivals behind the lock remain unread")
        model.hidden = false
        chat.readPresentation(shown, generation: 4, model)
        chat.readLayout(layout(chat.readHead, generation: 4), model)
        await settle()
        expect(model.receipts.suffix(3).map(\.message) == ["locked-arrival", "locked-arrival", "locked-arrival"], "unlocking reads the actually visible arrival")
    }

    private static func previewsAndJumps() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room", jump: "older"))
        model.saved = [message("head"), message("older")]
        await chat.read(model, seen: false)
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.isEmpty, "a conversation used as a saved media reader has no automatic presentation")
        var preview = shown
        preview.preview = true
        chat.readPresentation(preview, generation: 2, model)
        chat.readLayout(layout(chat.readHead, generation: 2), model)
        await settle()
        expect(model.receipts.isEmpty, "a preview cannot acquire viewed or opened side effects")
        var jumping = shown
        jumping.jumping = true
        chat.readPresentation(jumping, generation: 3, model)
        chat.readLayout(layout(chat.readHead, generation: 3), model)
        await settle()
        expect(model.receipts.isEmpty, "a pending initial jump cannot briefly mark the initial bottom read")
        chat.readPresentation(shown, generation: 4, model)
        chat.readLayout(layout(chat.readHead, y: -200, generation: 4), model)
        await settle()
        expect(model.receipts.isEmpty, "jump completion preserves unread while the actual newest end is offscreen")
        chat.readLayout(layout(chat.readHead, generation: 4), model)
        await settle()
        expect(model.receipts.count == 3, "jumping back to a visible newest end restores read behavior")
    }

    private static func accountBoundaries() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("old-owner-head")]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        model.accountGeneration += 1
        model.account = "generated-second-owner"
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.isEmpty, "a reused same-numbered chat cannot read messages for another account")
        model.accountGeneration += 1
        model.account = "generated-owner"
        chat.readPresentation(shown, generation: 2, model)
        chat.readLayout(layout(chat.readHead, generation: 2), model)
        await settle()
        expect(model.receipts.isEmpty, "returning to the original account cannot revive an old view generation")
        let reopened = Conversation(.init(id: room, name: "Generated room"))
        reopened.readPresentation(shown, generation: 1, model)
        await reopened.read(model)
        model.accountBusy = true
        reopened.readLayout(layout(reopened.readHead), model)
        await settle()
        expect(model.receipts.isEmpty, "account transitions suppress automatic writes immediately")
        model.accountBusy = false
        model.inbox = "/tmp/generated-reopened.sqlite"
        reopened.readLayout(layout(reopened.readHead), model)
        await settle()
        expect(model.receipts.isEmpty, "reopening another inbox invalidates the original scope")
    }

    private static func lateReceipt() async {
        for boundary in ["lock", "background", "navigation", "scroll", "account", "new-head", "cover"] {
            let model = Model(), chat = Conversation(.init(id: room, name: "Generated room")), paused = ReadVisibilityPause()
            model.saved = [message("head")]
            model.beforeViewed = { await paused.pause() }
            chat.readPresentation(shown, generation: 1, model)
            await chat.read(model)
            chat.readLayout(layout(chat.readHead), model)
            await paused.started()
            switch boundary {
            case "lock": model.hidden = true
            case "background": model.foreground = false
            case "navigation": model.shownThread = "generated-other-room"
            case "scroll": chat.readLayout(layout(chat.readHead, y: -80), model)
            case "account": model.accountGeneration += 1
            case "new-head":
                model.saved.insert(message("arrived-during-write"), at: 0)
                await chat.read(model)
            default:
                var covered = shown
                covered.covered = true
                chat.readPresentation(covered, generation: 2, model)
            }
            paused.release()
            await settle()
            expect(model.receipts.map(\.operation) == ["viewed"], "\(boundary) during the bridge await suppresses both opened and expiry afterward")
        }
    }

    private static func accountChangesDuringLoad() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room")), paused = ReadVisibilityPause()
        model.saved = [message("old-account-page")]
        model.beforeMessages = { await paused.pause() }
        chat.readPresentation(shown, generation: 1, model)
        let read = Task { await chat.read(model) }
        await paused.started()
        model.accountGeneration += 1
        model.account = "generated-second-owner"
        paused.release()
        await read.value
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.isEmpty, "a page completing after an account switch cannot read for the new account")
    }

    private static func groupedPhotos() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        let photo: (String, Int) -> Message = { id, index in
            message(id, fields: ["kind": "Image", "body": "", "set": ["id": "generated-set", "index": index]])
        }
        model.saved = [photo("latest-photo", 0), photo("oldest-photo", 1)]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        expect(chat.lines.count == 1 && chat.lines[0].id == "oldest-photo", "the production photo run keeps its historical row identity")
        expect(chat.lines[0].ids.contains(chat.readHead!.id), "the newest receipt head can be measured by its containing photo row")
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.map(\.message) == ["latest-photo", "latest-photo", "latest-photo"], "a grouped row marks its newest history message, independently of selection order")
    }

    private static func galleryReplies() async {
        let original = Spot(id: room, name: "Generated room", encrypted: true, group: true, jump: "older", firstUnread: "older")
        let target = original.showing("photo", reply: true)
        expect(target.id == room && target.encrypted && target.group && target.jump == "photo", "gallery preserves chat identity")
        expect(target.replyOnOpen && target.firstUnread == nil, "gallery reply overrides the unread destination")
        expect(!target.showing("pin").replyOnOpen, "a later jump cannot reapply a reply")
        let model = Model(), chat = Conversation(target)
        model.saved = [message("photo", fields: ["kind": "Image"]), message("movie", fields: ["kind": "Video"]),
                       message("once", fields: ["kind": "OncePhoto"]), message("gone", fields: ["kind": "Image", "unsent": true]),
                       message("foreign", fields: ["kind": "Image", "thread": "another"])]
        var info: Row = ["send_kind": 2]
        model.answer = { op, _ in op == "info" ? info : [:] }
        await chat.read(model)
        expect(chat.mediaReply("photo")?.id == "photo" && chat.mediaReply("movie")?.id == "movie", "resolve individual gallery items from history")
        for id in ["once", "gone", "foreign", "missing"] {
            expect(chat.mediaReply(id) == nil, "drop unavailable or ineligible gallery target \(id)")
        }
        for fields in [["send_kind": 1, "folder": "requests"] as Row, ["send_kind": 2, "blocked": true], ["send_kind": 0]] {
            info = fields
            await chat.read(model)
            expect(chat.mediaReply("photo") == nil, "closed or held chats have no gallery replies")
        }
    }

    private static func historyWindow() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.saved = [message("latest")]
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        var calls: [String] = []
        func row(_ number: Int) -> Row { ["id": String(number), "thread": room, "sender": "peer", "body": "Saved", "at": Double(number) * 1000] }
        model.answer = { operation, fields in
            calls.append(operation)
            switch operation {
            case "from":
                let n = Int(fields["message"] as! String)!
                expect(fields["limit"] as? Int == 41, "only a bounded older page is requested")
                return ["rows": (0...40).map { row(n - $0) }, "cursor": "older", "newer": String(n)]
            case "newer":
                let n = Int(fields["cursor"] as! String)!
                expect(fields["limit"] as? Int == 40, "only the nearest newer neighbors are requested")
                return ["rows": (1...40).reversed().map { row(n + $0) }, "newer": "more"]
            default: return [:]
            }
        }
        let found = await chat.find("9000", model)
        expect(found && calls == ["from", "newer"], "an old hit needs two reads regardless of its distance")
        expect(chat.inHistory && chat.rows.count == 81 && chat.rows[40].id == "9000", "exact message centered in history")
        expect(chat.newerAnchor == "9040" && chat.olderAnchor == "8960", "each boundary is a reachable anchor")
        let moved = await chat.find("8960", model, moveWindow: true)
        expect(moved && chat.rows[40].id == "8960", "paging can re-center an already visible boundary")
        model.saved = [message("arrival")]
        await chat.read(model)
        expect(chat.rows[40].id == "8960" && chat.readHead == nil, "a new message does not displace a historical selection")
        chat.readLayout(layout(.init(id: "9000")), model)
        await settle()
        expect(model.receipts.isEmpty && model.outbox.rows.first?.id == "latest", "historical rows never act as the live head")
        model.answer = { _, _ in ["rows": [["id": "8960", "thread": "another"]]] }
        await chat.read(model)
        expect(chat.rows.isEmpty && chat.inHistory, "invalid or removed anchors cannot expose stale messages or read the live chat")
        let live = await chat.latest(model)
        expect(live && !chat.inHistory && chat.readHead?.id == "arrival", "jump to latest restores fresh rows")
        chat.readLayout(layout(chat.readHead), model)
        await settle()
        expect(model.receipts.map(\.message) == ["arrival", "arrival", "arrival"], "only the newly visible head triggers receipts")
        model.answer = { _, _ in model.accountGeneration += 1; return ["rows": [row(8000)]] }
        let stale = await chat.find("8000", model)
        expect(!stale && chat.rows.first?.id == "arrival", "an account change invalidates the anchor response")
    }

    private static func onlineHistory() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Generated room"))
        model.online = true
        chat.readPresentation(shown, generation: 1, model)
        var low = 4000, high = 6000, requests = 0
        func row(_ n: Int) -> Row { ["id": String(n), "thread": room, "at": Double(n * 1000), "sender": "peer"] }
        model.answer = { op, fields in
            switch op {
            case "from": return ["rows": [row(5), row(4), row(1)], "cursor": "older", "newer": "next"]
            case "newer": return ["rows": [row(10), row(6)], "newer": "newer"]
            case "edges":
                expect(fields["at_ms"] as? Int == 5000, "edges use the selected message's timestamp")
                return ["from_ms": low, "to_ms": high]
            case "around":
                requests += 1
                let at = fields["at_ms"] as? Int
                if requests == 1 { return ["state": 4] }
                if requests == 2 {
                    expect(at == 5000 && fields["top_ms"] as? Int == 4000 && fields["bottom_ms"] as? Int == 6000, "request the contiguous range")
                    return ["state": 1]
                }
                if requests == 3 {
                    expect(at == 0 && fields["top_ms"] as? Int == 0 && fields["bottom_ms"] as? Int == 0, "poll without enqueuing another request")
                    high = 0
                }
                if requests == 5 { low = 0 }
                return ["state": 2]
            default: return [:]
            }
        }
        let opened = await chat.find("5", model)
        expect(opened && chat.rows.map(\.id) == ["6", "5", "4"], "disconnected stretches remain hidden")
        expect(chat.olderAnchor == nil && chat.newerAnchor == nil, "cannot page across a gap")
        guard let gap = chat.gap else { preconditionFailure("missing history request") }
        await chat.fill(gap, model)
        expect(chat.failedGap == gap && chat.rows.count == 3, "a failed request allows retry with rows intact")
        await chat.fill(gap, model)
        expect(chat.failedGap == nil && chat.newerAnchor == "10" && chat.olderAnchor == nil, "the newly joined side becomes navigable")
        guard let remaining = chat.gap else { preconditionFailure("missing older edge") }
        await chat.fill(gap, model)
        expect(requests == 3, "superseded range does not trigger an extra read")
        await chat.fill(remaining, model)
        expect(chat.failedGap == remaining && requests == 4, "unchanged bounds never auto-loop")
        model.hidden = true
        await chat.fill(remaining, model)
        expect(requests == 4, "locking stops gap requests")
        model.hidden = false
        await chat.fill(remaining, model)
        expect(chat.gap == nil && chat.olderAnchor == "1" && chat.newerAnchor == "10", "both sides of a joined range are reachable")
        expect(chat.readHead == nil && model.receipts.isEmpty, "gap loading cannot send receipts")
    }

    private static func presence() {
        let now = Date(timeIntervalSince1970: 1800000000)
        let live = InboxPresence(until: now.addingTimeInterval(20), last: nil, person: "friend")
        let recent = InboxPresence(until: .distantPast, last: now.addingTimeInterval(-900))
        let old = InboxPresence(until: .distantPast, last: now.addingTimeInterval(-3600))
        let active = ["room": live, "friend": live, "recent": recent, "team": live, "old": old]
        let chats = ["recent", "team", "room", "friend", "old"].map { Chat(["id": $0, "group": $0 == "team"], me: "me") }
        let people = RecentContact.visible(chats: chats, active: active, now: now, enabled: true)
        expect(people.map(\.id) == ["friend", "recent"] && people.first?.chat.id == "room", "encrypted thread maps to one person, excludes groups and stale contacts")
        expect(people.map(\.spoken) == ["active now", "active 15 minutes ago"], "active and recent labels")
        expect(RecentContact.visible(chats: chats, active: active, now: now, enabled: false).isEmpty, "hidden presence takes immediate effect")
        expect(RecentContact.visible(chats: chats, active: active, now: now.addingTimeInterval(3600), enabled: true).isEmpty, "presence disappears as the clock advances")
        expect(InboxPresence(until: now, last: now).minutes(at: now) == 1, "just inactive shows one minute")
    }

    private static func retryMessages() async {
        let model = Model(), chat = Conversation(.init(id: room, name: "Retry"))
        model.failMessages = true
        await chat.read(model)
        expect(!chat.loaded && chat.readFailed, "an initial read failure ends the loading indicator")
        model.failMessages = false
        model.saved = [message("kept")]
        await chat.read(model)
        expect(chat.loaded && !chat.readFailed && chat.rows.first?.id == "kept", "retry fills the same screen")
        model.failMessages = true
        await chat.read(model)
        expect(chat.readFailed && chat.rows.first?.id == "kept", "a refresh failure preserves visible content")
        model.failMessages = false
        await chat.read(model)
        expect(!chat.readFailed && model.receipts.isEmpty, "successful retry clears the error and never marks unseen content")
        model.failMessages = true
        model.beforeMessages = { model.accountGeneration += 1 }
        await chat.read(model)
        expect(!chat.readFailed, "a superseded account's failure cannot publish into the new account")
    }

    private static func recovery() async {
        let model = Model(), restore = HistoryRestore()
        model.online = true
        var steps: [String] = []
        var stage = 0
        model.answer = { operation, fields in
            steps.append(operation)
            if operation == "restore_state" { return ["stage": stage, "tries": 8] }
            if operation == "restore_look" { expect(fields.isEmpty, "lookup never sends a PIN"); stage = 1 }
            if operation == "restore_pin" { stage = 3 }
            return ["started": true]
        }
        model.encryption = "registering"
        await restore.check(model, history: 0)
        model.encryption = "online"; model.hidden = true
        await restore.check(model, history: 0)
        model.hidden = false; model.shareReady = false
        await restore.check(model, history: 0)
        expect(steps.isEmpty, "no discovery while offline, locked or backgrounded")
        model.shareReady = true
        await restore.check(model, history: 0)
        await restore.check(model, history: 0)
        expect(steps == ["restore_state", "restore_look", "restore_state"] && restore.status?.checking == true,
               "only one lookup while secure storage responds")
        stage = 2
        await restore.check(model, history: 1)
        guard let ready = restore.status, let origin = restore.scope else { preconditionFailure("missing restore prompt") }
        expect(ready.asksPIN && ready.tries == 8, "only safe ready state offers a PIN")
        await restore.check(model, history: 1)
        await restore.submit(model, origin: origin, expected: ready, pin: "123")
        await restore.submit(model, origin: origin, expected: ready, pin: "１２３４５６")
        model.session = 2
        await restore.submit(model, origin: origin, expected: ready, pin: "000000")
        expect(steps.count == 4, "no automatic submit, malformed PIN or earlier session confirmation")
        await restore.check(model, history: 0)
        guard let current = restore.scope else { preconditionFailure() }
        await restore.submit(model, origin: current, expected: ready, pin: "000000")
        await restore.submit(model, origin: current, expected: ready, pin: "000000")
        model.encryption = "failed"
        await restore.check(model, history: 2)
        expect(steps.filter { $0 == "restore_pin" }.count == 1 && restore.status?.stage == .joined, "one explicit submission, followed by joined")
        model.encryption = "online"
        stage = 9
        await restore.check(model, history: 3)
        expect(restore.status?.stage == .failed, "lost secure storage invalidates joined")
        for value in [0, 1, 3, 4, 5, 6, 8, 9] {
            expect(HistoryRestore.Status(["stage": value, "tries": 8], checking: false)?.asksPIN == false, "unsupported stage never prompts")
        }
        for code in [2, 7] {
            for count in [nil, 0, 3] as [Int?] {
                var row: Row = ["stage": code]; row["tries"] = count
                expect(HistoryRestore.Status(row, checking: false)?.stage == .fewTries, "reserved attempts cannot be used")
            }
        }
        restore.reset()
        stage = 8
        await restore.check(model, history: 0)
        await restore.check(model, history: 0)
        expect(restore.status?.stage == .unsettled && !steps.contains("restore_settle"), "no automatic settlement")
        model.accountGeneration += 1
        await restore.submit(model, origin: current, expected: .init(.unsettled, tries: 8))
        expect(!steps.contains("restore_settle"), "confirmation cannot cross account boundaries")
    }

    private static func restoredChats() async {
        let model = Model()
        model.online = true
        var older: [Int] = []
        model.answer = { operation, fields in
            if operation == "info" { return ["encrypted": true] }
            if operation == "older" {
                older.append(fields["shown_ms"] as? Int ?? -1)
                if older.count == 1 { return ["state": 4] }
                if older.count == 3 { return ["state": 5] }
                model.saved = [message("returning")]
                return ["state": 2]
            }
            return operation == "older_state" ? ["state": 4] : [:]
        }
        let chat = Conversation(.init(id: room, name: "Encrypted", encrypted: true))
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model)
        await chat.openRestoredHistory(model, session: 1)
        await chat.openRestoredHistory(model, session: 1)
        expect(older == [0] && chat.historyUnavailable, "no row needed to load an empty chat, no automatic retry loop")
        await chat.openRestoredHistory(model, session: 1, retry: true)
        expect(older == [0, 0] && chat.rows.first?.id == "returning" && !chat.historyUnavailable, "retry shows imported history")
        model.session = 2
        await chat.openRestoredHistory(model, session: 1)
        await chat.openRestoredHistory(model, session: 2)
        expect(older.last == Int.max && older.count == 3, "compare saved encrypted rows on a new session")
        expect(chat.historyUnavailable, "a failed background comparison exposes retry")
        expect(model.receipts.isEmpty, "history reads never acknowledge offscreen messages")
    }
}
