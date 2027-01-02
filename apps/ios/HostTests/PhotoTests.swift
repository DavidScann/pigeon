import Foundation

/// Android/Rust regression cases, using only made-up rows and the production Swift models.
@main enum PhotoTests {
    private static var checks = 0
    private static let epoch = 1_700_000_000_000.0

    static func main() {
        metadata()
        explicitSets()
        legacyPhotos()
        barriers()
        unreadAndJumps()
        rowDecoration()
        pagedRows()
        gallery()
        layouts()
        print("PASS \(checks) photo assertions")
    }

    private static func check(_ yes: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1
        precondition(yes(), "PhotoTests.swift:\(line): \(why)")
    }

    private static func photo(_ id: String, _ index: Int? = nil, set: String = "S", at: Double = 0,
                              sender: String = "demo-peer", thread: String = "demo-chat", kind: Kind = .image,
                              fields: Row = [:]) -> Message {
        var row: Row = ["id": id, "thread": thread, "sender": sender, "kind": kind.rawValue, "at": epoch + at]
        if let index { row["set"] = ["id": set, "index": index] }
        row.merge(fields) { _, new in new }
        return Message(row, me: "demo-owner")
    }

    /// Tests name history in reading order; the engine hands it back newest first.
    private static func rows(_ old: [Message], unread: String? = nil) -> [[String]] {
        PhotoRuns.arrange(Array(old.reversed()), firstUnread: unread).map { $0.photos.map(\.id) }
    }

    private static func metadata() {
        let wire = Data(#"{"id":"json","thread":"demo-chat","sender":"demo-peer","kind":"Image","at":1700000000000,"set":{"id":"DEMO","index":4}}"#.utf8)
        let decoded = try! JSONSerialization.jsonObject(with: wire) as! Row
        check(Message(decoded, me: "demo-owner").set == Message.PhotoSet(id: "DEMO", index: 4), "actual JSON numeric fields decode with the bridge schema")
        let one = photo("a", 2)
        check(one.set == Message.PhotoSet(id: "S", index: 2), "the bridge's set and index are read")
        check(photo("a").set == nil, "older history has no set")
        check(photo("a", fields: ["set": ["id": "", "index": 0]]).set == nil, "an empty set name is absent")
        check(photo("a", fields: ["set": ["id": "S"]]).set == nil, "an incomplete set is absent")
        check(photo("a", fields: ["set": ["id": "S", "index": -1]]).set == nil, "a negative selection index is absent")
        check(one != photo("a", 1), "arrival of corrected set order invalidates the displayed row")
        check(one != photo("a", 2, set: "T"), "a changed set identity invalidates the displayed row")
    }

    private static func pagedRows() {
        let rows = [
            photo("after", at: 9_000_000, kind: .text),
            photo("text", at: 3_000, kind: .text),
            photo("third", 0, at: 2_000),
            photo("second", 1, at: 1_000),
            photo("first", 1, at: 500),
            photo("legacy2", at: 30),
            photo("legacy1", at: 0),
            photo("event", at: -1, kind: .text, fields: ["event": true]),
            photo("older", at: -10_000, sender: "other", kind: .text),
            photo("yesterday", at: -86_400_000, kind: .text)
        ]
        for boundary in [nil] + rows.map({ Optional($0.id) }) {
            let expected = PhotoRuns.lines(rows, firstUnread: boundary)
            for split in 0...rows.count {
                let head = Array(rows.prefix(split))
                let initial = PhotoRuns.lines(head, firstUnread: boundary)
                let actual = PhotoRuns.extending(initial, rows: head, with: Array(rows.dropFirst(split)), firstUnread: boundary)
                check(actual == expected, "appending across photos, unread, author and date boundaries matches a full render")
            }
        }
    }

    private static func explicitSets() {
        let shuffled = [photo("c", 2), photo("a", 0), photo("b", 1)]
        check(rows(shuffled) == [["a", "b", "c"]], "selection indexes order simultaneous photos")
        check(rows([photo("a", 0), photo("b", 1, at: 120_001)]) == [["a", "b"]], "an upload delay does not split a known set")
        check(rows([photo("a", 0), photo("b", 1, set: "T")]) == [["a"], ["b"]], "different sets never merge")
        check(rows([photo("a", 0), photo("b", 1, sender: "another-demo-peer")]) == [["a"], ["b"]], "a sender change splits even the same set ID")
        check(rows([photo("a", 0), photo("b", 1, thread: "another-demo-chat")]) == [["a"], ["b"]], "set IDs are scoped by conversation")
        check(rows([photo("b", 1), photo("a", 1), photo("c", 2)]) == [["b", "a", "c"]], "duplicate indexes keep reading order")
        check(rows([photo("c", 5), photo("a", 0), photo("b", 3)]) == [["a", "b", "c"]], "a partial page keeps available selection indexes")
        check(rows([photo("a", 0), photo("b", 1, kind: .video), photo("c", 2, kind: .camera)]) == [["a", "b", "c"]], "ordinary photos and videos share their set")
        check(rows([]).isEmpty, "empty history has no rows")
        check(rows([photo("a", 0)]) == [["a"]], "a partially arrived set starts as a single row")
        for count in 2...20 {
            let arriving = (0..<count).reversed().map { photo("p\($0)", $0) }
            check(rows(arriving) == [(0..<count).map { "p\($0)" }], "arrival order never scrambles a set of \(count)")
        }
    }

    private static func legacyPhotos() {
        for delta in [0.0, 1, 2, 99, -99] {
            check(rows([photo("a"), photo("b", at: delta)]) == [["a", "b"]], "legacy timestamps within 100 ms join: \(delta)")
        }
        for delta in [100.0, -100, 1014, 119_999] {
            check(rows([photo("a"), photo("b", at: delta)]) == [["a"], ["b"]], "one-after-another legacy photos stay separate: \(delta)")
        }
        check(rows([photo("a"), photo("b", at: 99), photo("c", at: 198)]) == [["a", "b", "c"]], "the fallback compares adjacent timestamps")
        check(rows([photo("a"), photo("b", 0)]) == [["a"], ["b"]], "old and explicit sets never merge")
        check(rows([photo("a", 0), photo("b")]) == [["a"], ["b"]], "explicit and old sets never merge in reverse either")
        check(rows([photo("a"), photo("b", sender: "other")]) == [["a"], ["b"]], "legacy fallback respects the sender")
    }

    private static func barriers() {
        let a = photo("a", 0), c = photo("c", 2)
        let stops: [Message] = [
            photo("b", 1, fields: ["body": "A caption remains visible"]),
            photo("b", 1, fields: ["reply": ["id": "original", "excerpt": "An answer"]]),
            photo("b", 1, fields: ["card": ["title": "An attached card"]]),
            photo("b", 1, fields: ["unsent": true]),
            photo("b", 1, fields: ["event": true]),
            photo("b", 1, kind: .gif), photo("b", 1, kind: .text),
            photo("b", 1, kind: .sticker), photo("b", 1, kind: .document),
            photo("b", 1, kind: .oncePhoto), photo("b", 1, kind: .replayPhoto)
        ]
        for stop in stops {
            check(rows([a, stop, c]) == [["a"], ["b"], ["c"]], "captions, replies, cards, GIFs and other messages split sets: \(stop.kind)")
        }
        check(rows([photo("a", 0, fields: ["reactions": "❤️ 1", "pinned": true]), c]) == [["a", "c"]], "a tile keeps its own reactions and pin without breaking its set")
    }

    private static func unreadAndJumps() {
        let old = [photo("c", 2), photo("a", 0), photo("b", 1)]
        check(rows(old, unread: "a") == [["c"], ["a", "b"]], "the first unread starts a new row before selection sorting")
        check(rows(old, unread: "b") == [["a", "c"], ["b"]], "an unread boundary inside an unsorted set is retained")
        check(rows(old, unread: "missing") == [["a", "b", "c"]], "a boundary outside this page has no effect")
        let line = PhotoRuns.lines(Array(old.reversed()), firstUnread: nil)[0]
        check(line.id == "c", "jump identity follows history, not the reordered front photo")
        check(line.message.id == "b", "delivery and seen status follow the newest message")
        check(line.ids == ["a", "b", "c"], "every grouped message remains addressable")
        for id in line.ids {
            check([line].first { $0.ids.contains(id) }?.id == "c", "jump to \(id) resolves to the grouped row")
        }
        let split = PhotoRuns.lines(Array(old.reversed()), firstUnread: "a")
        check(split.count == 2 && split[0].unread && split[0].id == "a", "the unread divider names the actual first unread")
        check(split[0].first && split[1].last, "sender bubbles do not bridge an unread divider")
        check(PhotoRuns.lines([photo("a")], firstUnread: nil)[0].photos.isEmpty, "single messages retain ordinary bubble rendering")
    }

    private static func rowDecoration() {
        let old = [photo("a", at: 0, kind: .text), photo("b", at: 1_000, kind: .text),
                   photo("c", at: 3_602_000, kind: .text)]
        let lines = Array(PhotoRuns.lines(Array(old.reversed()), firstUnread: nil).reversed())
        check(lines[0].time != nil && lines[1].time == nil && lines[2].time != nil, "time dividers remain attached to the beginning of history runs")
        check(lines[0].first && !lines[0].last && !lines[1].first && lines[1].last, "ordinary sender bubble grouping is retained")
        let separated = PhotoRuns.lines([photo("b", sender: "second", kind: .text), old[0]], firstUnread: nil)
        check(separated.allSatisfy { $0.first && $0.last }, "a sender change keeps separate bubble ends")
    }

    private static func gallery() {
        let a = photo("a", 0), b = photo("b", 1), c = photo("c", 2)
        let before = photo("older", at: -1_000), after = photo("newer", at: 1_000)
        let newest = [after, b, a, c, before]
        check(PhotoRuns.gallery(newest, start: b).map(\.id) == ["older", "a", "b", "c", "newer"], "chat pages follow the selected set order between neighbouring messages")
        check(PhotoRuns.gallery(newest, start: b, firstUnread: "a").map(\.id) == ["older", "c", "a", "b", "newer"], "the viewer uses the same unread split as the visible rows")
        check(PhotoRuns.gallery(newest, start: b, listed: true).map(\.id) == ["older", "c", "a", "b", "newer"], "shared galleries keep the server's time and ID order, with older media on the left")
        let caption = photo("caption", 1, fields: ["body": "Keep this caption"])
        let gif = photo("gif", 1, kind: .gif)
        let mixed = [after, c, gif, b, caption, a, before]
        check(PhotoRuns.gallery(mixed, start: gif).map(\.id) == ["older", "a", "caption", "b", "gif", "c", "newer"], "captions and GIFs remain individual pages and never join the photos either side")
        let bad = [photo("unsent", fields: ["unsent": true]), photo("event", fields: ["event": true]),
                   photo("text", kind: .text), photo("once", kind: .oncePhoto), photo("foreign", thread: "other")]
        check(PhotoRuns.gallery(bad + [a, a], start: a).map(\.id) == ["a"], "non-media, unsent, event, view-once, foreign, and duplicate rows do not enter the viewer")
        check(PhotoRuns.gallery([], start: a).map(\.id) == ["a"], "a selected photo outside loaded history opens by itself")
        let reordered = PhotoRuns.gallery(newest, start: b)
        check(reordered.firstIndex { $0.id == b.id } == 2, "the tapped identity survives reordering")
        let picked = [a, b, c]
        check(PhotoRuns.gallery(Array(picked.reversed()), start: b, listed: true).map(\.id) == ["a", "b", "c"], "a pile's viewer stays in the selection order of its own album")
        check(PhotoRuns.title([a, b]) == "2 photos", "the picker names photos")
        check(PhotoRuns.title([a, photo("v", kind: .video)]) == "2 photos and videos", "mixed sets name videos too")
        check(PhotoRuns.title([photo("v1", kind: .video), photo("v2", kind: .video)]) == "2 videos", "video sets are named correctly")
        check(PhotoRuns.position(c, at: 2, count: 8) == "Photo 3 of 8", "each card has an accessible position")
    }

    private static func layouts() {
        check(PhotoLayout(count: 0, own: false).cards.isEmpty, "an empty layout is safe")
        for count in 2...20 {
            for own in [false, true] {
                let layout = PhotoLayout(count: count, own: own)
                check(layout.stacked == (count > 3), "only four or more form a pile")
                check(layout.cards.count == min(count, 4), "no more than four pictures are decoded for a pile")
                check(layout.cards.map(\.index) == Array(0..<min(count, 4)), "the first picked photos form the visible cards")
                if count <= 3 {
                    check(layout.cards.allSatisfy { $0.angle == 0 }, "spread cards lie straight")
                    check(layout.cards.last?.x == (own ? 56 : 0), "the last card meets its sender's edge")
                    check(layout.cards.map(\.y) == (count == 2 ? [0, 140] : [0, 140, 280]), "spread cards step downward")
                } else {
                    check(layout.cards.first?.angle == 0 && layout.cards.dropFirst().allSatisfy { $0.angle != 0 }, "only a pile's front lies straight")
                    check(layout.width == 194 && layout.height == 204, "large sets stay bounded to one pile")
                }
            }
        }
    }
}
