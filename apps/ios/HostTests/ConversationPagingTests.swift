import Foundation

/// Exercises the real Conversation, including late bridge answers and retained cursor pages.
@main @MainActor enum ConversationPagingTests {
    private static let room = "generated-room"
    private static let shown = ReadVisibility.Context(presented: true, foreground: true, unlocked: true, shown: true)
    private static var checks = 0

    private static func expect(_ value: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1
        precondition(value(), "ConversationPagingTests.swift:\(line): \(why)")
    }

    private static func row(_ number: Int, body: String = "Generated") -> Row {
        ["id": String(number), "thread": room, "sender": "generated-peer",
         "kind": "Text", "body": body, "at": Double(number * 1000)]
    }

    private static func messages(_ numbers: ClosedRange<Int>) -> [Message] {
        numbers.reversed().map { Message(row($0), me: "generated-owner") }
    }

    private static func open(_ model: Model, encrypted: Bool = false) async -> Conversation {
        let chat = Conversation(Spot(id: room, name: "Generated", encrypted: encrypted))
        chat.readPresentation(shown, generation: 1, model)
        await chat.read(model, seen: false)
        return chat
    }

    static func main() async {
        await cachedPages()
        await overlappingTriggers()
        await edgeDuringRefresh()
        await scrollDuringComparison()
        await compareDuringScroll()
        await pageBehindGap()
        await rejectedCursorAndFailures()
        await staleContinuations()
        await refreshDuringPaging()
        await remotePages()
        await remotePageWithSavedContinuation()
        await remoteInFlightAndRetry()
        await remoteRefreshAndCancellation()
        await savedGap()
        await emptySnapshot()
        print("Conversation paging: \(checks) regression checks passed")
    }

    private static func cachedPages() async {
        for encrypted in [false, true] {
            let model = Model()
            model.online = true
            model.saved = messages(1...500)
            var operations: [String] = []
            model.answer = { operation, _ in operations.append(operation); return [:] }
            let chat = await open(model, encrypted: encrypted)
            expect(chat.rows.map(\.id) == messages(441...500).map(\.id), "both chat types start at the newest 60 saved rows")
            for count in [140, 220, 300, 380] {
                let head = Array(chat.rows.prefix(60))
                await chat.reachedTop(model, after: chat.rows.last?.id)
                expect(chat.rows.count == count && Array(chat.rows.prefix(60)) == head, "one saved page appends without rereading the head")
            }
            expect(model.messageRequests.count == 5, "four older pages require four bridge round trips")
            expect(model.messageRequests.filter { $0.cursor == nil }.count == 1, "only the initial page starts from newest")
            expect(model.messageRequests.map(\.limit) == [60, 80, 80, 80, 80], "bridge work stays bounded as the displayed range grows")
            expect(operations == ["info", "pins", "edges"], "cached pages repeat no metadata, edge or remote request")
            expect(model.outbox.rows == chat.rows && model.receipts.isEmpty, "cached history refreshes outbox matches without reading offscreen messages")
        }
    }

    private static func overlappingTriggers() async {
        let model = Model(), pause = ReadVisibilityPause()
        model.saved = messages(1...300)
        let chat = await open(model), boundary = chat.rows.last!.id
        model.beforeMessagePage = { cursor, _ in if cursor != nil { await pause.pause() } }
        let first = Task { await chat.reachedTop(model, after: boundary) }
        await pause.started()
        for _ in 0..<12 { await chat.reachedTop(model, after: boundary) }
        expect(model.messageRequests.count == 2, "overlapping appearances share one in-flight page")
        pause.release()
        await first.value
        await chat.reachedTop(model, after: boundary)
        expect(model.messageRequests.count == 2 && chat.rows.count == 140, "a queued old-boundary callback cannot fetch the following page")
    }

    private static func edgeDuringRefresh() async {
        let model = Model(), pause = ReadVisibilityPause()
        model.saved = messages(1...300)
        let chat = await open(model)
        let edge = chat.rows.last!.id
        model.beforeMessagePage = { cursor, _ in if cursor == nil { await pause.pause() } }
        let refreshing = Task { await chat.read(model, seen: false) }
        await pause.started()
        for _ in 0..<4 { await chat.reachedTop(model, after: edge) }
        pause.release()
        await refreshing.value
        expect(chat.rows.count == 140, "a visible edge survives an overlapping refresh")
        expect(model.messageRequests.count == 3, "one refresh and one coalesced continuation")
    }

    private static func pageBehindGap() async {
        let model = Model()
        model.online = true
        model.saved = messages(1...200)
        var floor = 141_000, asked = 0
        model.answer = { operation, _ in
            if operation == "edges" { return ["from_ms": floor] }
            if operation == "older" { asked += 1; floor = 101_000; return ["state": 2] }
            return [:]
        }
        let chat = await open(model)
        await chat.reachedTop(model, after: "141")
        expect(asked == 1 && chat.rows.count == 100, "a saved page entirely behind a hole requests the missing range")
    }

    private static func scrollDuringComparison() async {
        let model = Model(), pause = ReadVisibilityPause()
        model.online = true
        model.saved = messages(1...300)
        model.answer = { operation, _ in operation == "info" ? ["encrypted": true] : [:] }
        let chat = await open(model, encrypted: true)
        var requests = 0
        model.beforeAsk = { operation, _ in if operation == "older_state" { await pause.pause() } }
        model.answer = { operation, fields in
            if operation == "older" {
                requests += 1
                expect(fields["shown_ms"] as? Int == Int.max, "opening compares the saved stretch")
                return ["state": 5]
            }
            return operation == "older_state" ? ["state": 4] : [:]
        }
        let opening = Task { await chat.openRestoredHistory(model, session: 1) }
        await pause.started()
        await chat.reachedTop(model, after: chat.rows.last?.id)
        expect(chat.fetching && chat.rows.count == 140 && requests == 1, "cached page finishes while network is stalled")
        pause.release()
        await opening.value
        expect(chat.historyUnavailable && chat.rows.count == 140, "failed comparison preserves the cached page")
        await chat.reachedTop(model, after: chat.rows.last?.id)
        expect(chat.rows.count == 220 && requests == 1, "offline history stays available after failure")
    }

    private static func compareDuringScroll() async {
        let model = Model(), pause = ReadVisibilityPause(), submitted = ReadVisibilityPause()
        model.online = true
        model.saved = messages(1...300)
        model.answer = { operation, _ in operation == "info" ? ["encrypted": true] : [:] }
        let chat = await open(model, encrypted: true)
        model.beforeMessagePage = { cursor, _ in if cursor != nil { await pause.pause() } }
        let local = Task { await chat.reachedTop(model, after: chat.rows.last?.id) }
        await pause.started()
        var requests = 0
        model.beforeAsk = { operation, _ in if operation == "older" { await submitted.pause() } }
        model.answer = { operation, _ in
            if operation == "info" { return ["encrypted": true] }
            if operation == "older" { requests += 1; return ["state": 2] }
            return [:]
        }
        let opening = Task { await chat.openRestoredHistory(model, session: 1) }
        await submitted.started()
        submitted.release()
        for _ in 0..<100 where requests == 0 { await Task.yield() }
        expect(requests == 1 && chat.fetching, "restore becoming ready during a local read starts the comparison")
        model.beforeMessagePage = nil
        pause.release()
        await local.value
        await opening.value
        await chat.openRestoredHistory(model, session: 1)
        expect(requests == 1 && !chat.fetching, "one comparison per session")
        expect(chat.rows == messages(161...300) && model.receipts.isEmpty, "comparison did not displace or acknowledge the newly appended rows")
    }

    private static func rejectedCursorAndFailures() async {
        let model = Model()
        model.saved = messages(1...240)
        var older = 0
        model.online = true
        model.answer = { operation, _ in if operation == "older" { older += 1 }; return [:] }
        let chat = await open(model)
        let removed = chat.rows.last!.id
        model.saved.removeAll { $0.id == removed }
        await chat.reachedTop(model, after: removed)
        expect(chat.rows.count == 60 && !chat.rows.contains { $0.id == removed }, "an expired cursor anchor rebuilds one fresh displayed range")
        expect(!chat.readFailed && older == 0, "cursor rejection does not become remote completion or a remote request")
        model.failMessages = true
        let previous = chat.rows
        await chat.reachedTop(model)
        expect(chat.readFailed && chat.rows == previous && !chat.historyUnavailable, "a failed continuation and refresh retain the current rows and expose retry")
        model.failMessages = false
        await chat.reachedTop(model)
        expect(!chat.readFailed && chat.rows.count == 140 && older == 0, "the same saved edge remains retryable after failure")
        model.pageAnswer = { _, _ in ([chat.rows[0]], nil) }
        let before = chat.rows
        await chat.reachedTop(model)
        expect(chat.rows == before && chat.readFailed, "a malformed overlapping page cannot duplicate rows or consume its cursor")
        model.pageAnswer = nil
        await chat.reachedTop(model)
        expect(!chat.readFailed && chat.rows.count == 220, "a malformed response leaves a valid continuation available")
    }

    private static func staleContinuations() async {
        for boundary in ["cancel", "lock", "account", "inbox", "navigation", "window"] {
            let model = Model(), pause = ReadVisibilityPause()
            model.saved = messages(1...200)
            let chat = await open(model), previous = chat.rows
            model.beforeMessagePage = { cursor, _ in if cursor != nil { await pause.pause() } }
            let task = Task { await chat.reachedTop(model) }
            await pause.started()
            switch boundary {
            case "cancel": task.cancel()
            case "lock": model.hidden = true
            case "account": model.accountGeneration += 1
            case "inbox": model.inbox += "-reopened"
            case "navigation": model.shownThread = "another"
            default:
                model.answer = { operation, _ in operation == "from" ? ["rows": [row(20)]] : [:] }
                let found = await chat.find("20", model, moveWindow: true)
                expect(found, "synthetic history jump succeeds before the continuation completes")
            }
            pause.release()
            await task.value
            expect(chat.rows == (boundary == "window" ? [Message(row(20), me: "generated-owner")] : previous), "late page cannot publish after \(boundary)")
            expect(model.receipts.isEmpty, "late history page cannot send read receipts after \(boundary)")
            if boundary == "cancel" {
                model.beforeMessagePage = nil
                await chat.reachedTop(model)
                expect(chat.rows.count == 140, "cancellation releases the paging slot for retry")
            }
        }
    }

    private static func refreshDuringPaging() async {
        let model = Model(), pause = ReadVisibilityPause()
        model.saved = messages(1...300)
        let chat = await open(model)
        model.beforeMessagePage = { cursor, _ in if cursor != nil { await pause.pause() } }
        let paging = Task { await chat.reachedTop(model) }
        await pause.started()
        model.beforeMessagePage = nil
        model.saved.insert(Message(row(301), me: "generated-owner"), at: 0)
        model.saved.removeAll { $0.id == "270" }
        let at = model.saved.firstIndex { $0.id == "260" }!
        model.saved[at] = Message(row(260, body: "Edited"), me: "generated-owner")
        await chat.read(model, seen: false)
        let refreshed = chat.rows
        pause.release()
        await paging.value
        expect(chat.rows == refreshed && chat.rows.first?.id == "301", "an older snapshot never overwrites a live refresh")
        expect(!chat.rows.contains { $0.id == "270" } && chat.message("260")?.body == "Edited", "refresh still sees expiry and edits away from the head")
        await chat.reachedTop(model)
        expect(chat.rows.count == 140 && Set(chat.rows.map(\.id)).count == 140, "the replacement snapshot has its own valid older cursor")
    }

    private static func remotePages() async {
        for encrypted in [false, true] {
            let model = Model()
            model.online = true
            model.saved = messages(921...1000)
            var older = 0, from: [String] = [], state = 2, metadata = 0
            model.answer = { operation, fields in
                if ["info", "edges"].contains(operation) { metadata += 1 }
                if operation == "older" {
                    older += 1
                    expect(fields["shown_ms"] as? Int == (older == 1 ? 921_000 : 841_000), "remote paging starts at the displayed oldest timestamp")
                    model.saved += messages(older == 1 ? 841...920 : 821...840)
                    return ["state": state]
                }
                if operation == "from" {
                    let anchor = fields["message"] as! String
                    from.append(anchor)
                    expect(fields["limit"] as? Int == 81, "a remote completion reads at most one anchored page")
                    let at = model.saved.firstIndex { $0.id == anchor }!
                    return ["rows": model.saved.dropFirst(at).prefix(81).map { row(Int($0.id)!) }]
                }
                return [:]
            }
            let chat = await open(model, encrypted: encrypted)
            await chat.reachedTop(model)
            expect(chat.rows.count == 80, "saved rows are used before asking the server")
            let retained = chat.rows
            await chat.reachedTop(model)
            expect(chat.rows.count == 160 && Array(chat.rows.prefix(80)) == retained, "remote backfill appends from a fresh tail snapshot")
            expect(model.messageRequests.count == 2 && metadata == 2 && from == ["921"], "remote completion does not reread the accumulated head or metadata")
            state = 3
            await chat.reachedTop(model)
            expect(chat.rows.count == 180 && chat.rows.last?.id == "821", "the final server page is displayed before recording completion")
            await chat.reachedTop(model)
            expect(older == 2 && !chat.fetching && !chat.historyUnavailable, "only an explicit complete answer stops further remote paging")
            expect(model.receipts.isEmpty, "server history never acknowledges offscreen messages")
        }
    }

    private static func remoteRefreshAndCancellation() async {
        let model = Model(), pause = ReadVisibilityPause()
        model.online = true
        model.saved = messages(941...1000)
        var older = 0, from = 0, state = 1, refresh = false
        let chat = await open(model)
        model.answer = { operation, fields in
            if operation == "older" { older += 1; return ["state": state] }
            if operation == "older_state" { return ["state": 2] }
            if operation == "from" {
                from += 1
                return ["rows": [row(941), row(940)]]
            }
            return [:]
        }
        model.beforeAsk = { operation, _ in
            if operation == "older_state" && !refresh { refresh = true; await chat.read(model, seen: false) }
        }
        await chat.reachedTop(model)
        expect(older == 1 && from == 1 && chat.rows.last?.id == "940", "a live refresh while polling still allows one bounded tail continuation")
        expect(model.messageRequests.count == 2, "the server completion adds no head reread after a live refresh")
        state = 3
        model.beforeAsk = { operation, _ in if operation == "from" { await pause.pause() } }
        let terminal = Task { await chat.reachedTop(model) }
        await pause.started()
        terminal.cancel()
        pause.release()
        await terminal.value
        model.beforeAsk = nil
        model.answer = { operation, _ in
            if operation == "older" { older += 1; return ["state": 3] }
            if operation == "from" { return ["rows": [row(940), row(939)]] }
            return [:]
        }
        await chat.reachedTop(model)
        expect(older == 3 && chat.rows.last?.id == "939", "cancelling the final local read cannot falsely finish remote history")
    }

    private static func remotePageWithSavedContinuation() async {
        let model = Model()
        model.online = true
        model.saved = messages(941...1000)
        let chat = await open(model)
        var older = 0, from = 0
        model.answer = { operation, _ in
            if operation == "older" { older += 1; model.saved += messages(741...940); return ["state": 3] }
            if operation == "from" { from += 1; return ["rows": (861...941).reversed().map { row($0) }, "cursor": "861"] }
            return [:]
        }
        await chat.reachedTop(model)
        expect(chat.rows.count == 140 && older == 1 && from == 1, "an imported server stretch publishes only one bounded page")
        await chat.reachedTop(model)
        await chat.reachedTop(model)
        expect(chat.rows.count == 260 && chat.rows.last?.id == "741", "remaining saved pages stay available after server completion")
        await chat.reachedTop(model)
        expect(older == 1 && from == 1 && model.messageRequests.count == 3, "a large import drains through saved cursors without another remote request")
    }

    private static func remoteInFlightAndRetry() async {
        let model = Model(), pause = ReadVisibilityPause()
        model.online = true
        model.saved = messages(941...1000)
        let chat = await open(model, encrypted: true)
        var older = 0, polls = 0, state = 1
        model.answer = { operation, _ in
            if operation == "older" { older += 1; return ["state": state] }
            if operation == "older_state" { polls += 1; return ["state": 1] }
            if operation == "from" { return ["rows": [row(941), row(940)]] }
            return [:]
        }
        model.beforeAsk = { operation, _ in if operation == "older_state" { await pause.pause() } }
        let task = Task { await chat.reachedTop(model) }
        await pause.started()
        for _ in 0..<12 { await chat.reachedTop(model) }
        expect(older == 1 && polls == 0 && chat.fetching, "scroll callbacks cannot enqueue another remote request while its result is polled")
        task.cancel()
        pause.release()
        await task.value
        expect(!chat.fetching && chat.rows.count == 60, "cancelling a poll releases its slot without publishing")
        model.beforeAsk = nil
        for failed in [0, 4] {
            state = failed
            await chat.reachedTop(model)
            expect(chat.historyUnavailable && chat.rows.count == 60, "unavailable and failed remote answers preserve retry")
        }
        state = 5
        await chat.reachedTop(model)
        expect(chat.rows.count == 61 && !chat.historyUnavailable, "Stored means a readable page, never remote completion")
        state = 4
        await chat.reachedTop(model)
        expect(older == 5 && chat.historyUnavailable, "a stored page does not falsely prevent the next remote request")
        expect(model.receipts.isEmpty, "neither polling, cancellation nor retry marks the conversation read")
    }

    private static func savedGap() async {
        let model = Model()
        model.online = true
        model.saved = messages(1...200)
        var floor = 181_000, older = 0
        model.answer = { operation, fields in
            if operation == "edges" { return ["from_ms": floor] }
            if operation == "older" {
                older += 1
                expect(fields["shown_ms"] as? Int == floor, "a disconnected stretch is fetched through its contiguous edge")
                floor = 161_000
                return ["state": 2]
            }
            return [:]
        }
        let chat = await open(model)
        expect(chat.rows.count == 20 && chat.rows.last?.id == "181", "saved rows beyond an online history gap stay hidden")
        await chat.reachedTop(model)
        expect(older == 1 && chat.rows.count == 40 && chat.rows.last?.id == "161", "gap filling revalidates the range instead of joining disconnected cached rows")
    }

    private static func emptySnapshot() async {
        let model = Model()
        model.online = true
        model.saved = messages(1...100)
        let chat = await open(model)
        var older = 0
        model.pageAnswer = { _, _ in ([], nil) }
        model.answer = { operation, _ in
            if operation == "older" { older += 1; return ["state": 4] }
            return [:]
        }
        await chat.reachedTop(model)
        expect(older == 1 && chat.historyUnavailable, "an emptied saved snapshot still reaches the server without waiting for a new row appearance")
        await chat.reachedTop(model)
        expect(older == 2, "a failed remote page remains retryable and never becomes complete")
    }
}
