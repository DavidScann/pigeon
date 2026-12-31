import Foundation

/// Production link detection, consent, cancellation and bridge payloads, with reserved names and fake I/O only.
@main @MainActor enum LinkDraftTests {
    private static var checks = 0
    private static let scope = LinkDraft.Scope(account: "generated-account", inbox: "/generated/inbox", thread: "room")!
    private static let link = "https://example.invalid/a"
    private static let other = "https://example.invalid/b"
    private static var candidate: LinkDraft.Candidate { make(link)! }
    private static var page: [String: Any] { ["url": link, "host": "forged.invalid", "title": "Generated title", "description": "Generated description", "picture": "https://pictures.invalid/a"] }
    private static var thumbnail: LinkDraft.Thumbnail { .init(jpeg: Data([0xFF, 0xD8, 0xFF, 0xD9]), width: 32, height: 24) }

    private struct Failed: Error, CustomStringConvertible { let description: String }
    private static func expect(_ value: @autoclosure () throws -> Bool, _ description: String, line: Int = #line) throws {
        checks += 1
        if try !value() { throw Failed(description: "Line \(line): \(description)") }
    }
    private static func make(_ text: String) -> LinkDraft.Candidate? { make(text, scope: scope) }
    private static func make(_ text: String, scope: LinkDraft.Scope?) -> LinkDraft.Candidate? {
        LinkDraft.Candidate(text: text, scope: scope, encrypted: true)
    }

    static func main() async throws {
        try detection()
        try lifecycle()
        try payloads()
        try await pipeline()
        print("Outgoing link preview: \(checks) offline regression checks passed")
    }

    private static func detection() throws {
        for (text, matched) in [
            ("see (\(link)).", link), ("‘\(link)’", link), ("\"\(link)\"", link),
            ("\(link)\n\(other)", link), ("one.invalid/a two.invalid/b", "one.invalid/a"),
            ("www.example.invalid", "www.example.invalid"), ("EXAMPLE.invalid/path", "EXAMPLE.invalid/path"),
            ("HTTP://example.invalid", "HTTP://example.invalid"), ("https://example.invalid/a_(b)", "https://example.invalid/a_(b)"),
            ("🌿 \(link)?a=1&b=2!", link + "?a=1&b=2"), ("\u{2003}\(link)\u{2003}", link)
        ] { try expect(LinkDraft.first(text) == matched, "deliberate link detection: \(text)") }
        for text in ["", "a missing.space", "example.invalid", "one.two!", "person@example.invalid/a", "www.a", "www..invalid/a",
                     "ftp://example.invalid/a", "file:///private/a", "javascript:alert(1)", "https://user:secret@example.invalid/a",
                     "https://example.invalid/\u{202e}hidden", "https://example.invalid\\private", "http:example.invalid/a",
                     "https://example..invalid/a", String(repeating: "a", count: 20_001) + link] {
            try expect(LinkDraft.first(text) == nil, "prose, malformed or unsafe input has no candidate")
        }
        try expect(LinkDraft.address("example.invalid/a") == link, "a bare host with a path uses HTTPS")
        try expect(LinkDraft.address("HTTP://example.invalid/a") == "HTTP://example.invalid/a", "explicit scheme is preserved")
        try expect(LinkDraft.address("https://example.invalid/" + String(repeating: "x", count: 4_096)) == nil, "bridge URL length is bounded")
        try expect(make("before \(link)") == make("after \(link) more words"), "surrounding text does not revisit a site")
        try expect(LinkDraft.Scope(account: nil, inbox: "i", thread: "r") == nil, "signed-out state has no scope")
        try expect(LinkDraft.Scope(account: "a", inbox: "", thread: "r") == nil, "an unopened store has no scope")
        try expect(LinkDraft.Scope(account: "a", inbox: "i", thread: "") == nil, "a missing chat has no scope")
        for (encrypted, editing, mentions, carrying, active) in [(false, false, false, false, true), (true, true, false, false, true),
                                                                (true, false, true, false, true), (true, false, false, true, true),
                                                                (true, false, false, false, false)] {
            try expect(LinkDraft.Candidate(text: link, scope: scope, encrypted: encrypted, editing: editing, mentions: mentions,
                                           carrying: carrying, active: active) == nil, "plain/edit/mention/attachment/inactive inputs never request a preview")
        }
    }

    private static func lifecycle() throws {
        var state = LinkDraft.State()
        let current = candidate, card = LinkDraft.Card(matched: link, page: page)!
        try expect(state.presentation(for: current) == .offer && state.work(for: current) == nil, "detecting or restoring a link offers consent without work")
        state.update(current)
        try expect(state.work(for: current) == nil && state.sending(for: current) == nil, "typing never authorizes a fetch or blocks plain sending")
        state.authorize(current)
        let first = state.work(for: current)!
        try expect(state.presentation(for: current) == .loading, "an explicit tap starts loading")
        state.receive(card, for: first, current: current)
        try expect(state.sending(for: current) == card && state.presentation(for: current) == .card(card), "metadata becomes usable before the picture")
        state.update(make("more \(link) words"))
        try expect(state.work(for: current) == first, "surrounding text preserves one authorized request")
        let second = make(other)!
        try expect(state.sending(for: second) == nil, "Send checks changed input before SwiftUI onChange runs")
        state.receive(card, for: first, current: second)
        try expect(state.sending(for: second) == nil, "changed input rejects a late card")
        state.update(second)
        state.update(current)
        state.authorize(current)
        let newest = state.work(for: current)!
        try expect(first != newest, "A to B to A creates a new consent ticket")
        try expect(Set([first, newest]).count == 2, "SwiftUI task identities distinguish request generations")
        state.receive(card, for: first, current: current)
        try expect(state.sending(for: current) == nil, "the first A response cannot overwrite the new A")
        state.receive(card, for: newest, current: current)
        let queued = state.sending(for: current)
        state.dismiss(current)
        try expect(state.presentation(for: current) == nil && state.work(for: current) == nil && state.sending(for: current) == nil, "dismissal removes card and request")
        try expect(queued == card, "the queued snapshot survives draft dismissal")
        state.update(make("more \(link)"))
        try expect(state.presentation(for: current) == nil, "surrounding text cannot undo dismissal")
        state.receive(card, for: newest, current: current)
        try expect(state.sending(for: current) == nil, "late image or page results cannot undo dismissal")
        state.update(nil)
        state.update(current)
        try expect(state.presentation(for: current) == .offer && state.work(for: current) == nil, "removing and restoring a link asks again")
        state.authorize(current)
        let failed = state.work(for: current)!
        state.finish(failed, current: current)
        try expect(state.presentation(for: current) == .unavailable && state.work(for: current) == nil, "failed metadata leaves plain sending and an explicit retry")
        state.receive(card, for: failed, current: current)
        try expect(state.sending(for: current) == nil, "a completed ticket cannot be replayed")
        for changed in [make(link, scope: LinkDraft.Scope(account: "other", inbox: scope.inbox, thread: scope.thread)),
                        make(link, scope: LinkDraft.Scope(account: scope.account, inbox: "other", thread: scope.thread)),
                        make(link, scope: LinkDraft.Scope(account: scope.account, inbox: scope.inbox, thread: "other")), nil] {
            state.authorize(current)
            let ticket = state.work(for: current)!
            state.receive(card, for: ticket, current: changed)
            try expect(!state.wants(ticket, current: changed) && state.sending(for: changed) == nil, "account/store/chat/visibility changes reject stale work")
        }
        state.clear()
        try expect(state.work(for: current) == nil && state.sending(for: current) == nil, "closing or sending clears consent")
    }

    private static func payloads() throws {
        let card = LinkDraft.Card(matched: link, page: page)!
        try expect(card.host == "example.invalid", "host comes from the actual URL, never the page's host label")
        let clean = LinkDraft.Card(matched: link, page: ["url": link, "title": " T\u{202e}itle\n here ", "description": " a\t b "])!
        try expect(clean.title == "Title here" && clean.description == "a b", "preview strings are plain, bounded, bidi-safe lines")
        try expect(LinkDraft.Card(matched: link, page: ["url": link, "title": ""])?.title == "example.invalid", "a picture-only page uses the host as its title")
        try expect(LinkDraft.Card(matched: link, page: ["url": "file:///tmp/preview", "title": "bad"]) == nil, "unusable bridge addresses cannot form a card")
        let pictured = card.pictured(thumbnail)
        try expect(try JSONDecoder().decode(LinkDraft.Card.self, from: JSONEncoder().encode(pictured)) == pictured, "queued preview round trip keeps metadata and JPEG bytes")
        for text in [link, "look \(link) now"] {
            let fields = LinkDraft.textFields(text, reply: "generated-reply", mentions: [], card: pictured, picture: "/generated/picture.jpg")
            let sent = fields["card"] as! [String: Any]
            try expect(fields["text"] as? String == text && fields["reply"] as? String == "generated-reply", "reply target and original text survive both link-only and caption sends")
            try expect(Set(sent.keys) == ["matched", "url", "title", "description", "picture", "width", "height"], "strict Rust card schema excludes host and image URL")
            try expect(sent["matched"] as? String == link && sent["picture"] as? String == "/generated/picture.jpg", "matched spelling and local thumbnail path cross the bridge")
            try expect(JSONSerialization.isValidJSONObject(fields), "send payload is valid JSON")
        }
        let noFile = LinkDraft.textFields(link, reply: nil, mentions: [], card: pictured)["card"] as! [String: Any]
        try expect(noFile["picture"] == nil && noFile["width"] == nil && noFile["height"] == nil, "an unavailable thumbnail file preserves a text-only card")
        try expect(LinkDraft.textFields(link, reply: nil, mentions: [], card: nil)["card"] == nil, "ordinary plain send has no card")
        try expect(LinkDraft.textFields(other, reply: nil, mentions: [], card: card)["card"] == nil, "a stale matched link is omitted at the sending boundary")
        let mentions: [[String: Any]] = [["person": "generated-person", "at": 0, "length": 1]]
        let named = LinkDraft.textFields(link, reply: "reply", mentions: mentions, card: card)
        try expect(named["card"] == nil && (named["mentions"] as? [[String: Any]])?.count == 1 && named["reply"] as? String == "reply", "mentions take precedence while preserving reply semantics")
        for small in [LinkDraft.Thumbnail(jpeg: Data(), width: 1, height: 1), .init(jpeg: Data([1]), width: 0, height: 1),
                      .init(jpeg: Data([1]), width: 641, height: 1), .init(jpeg: Data(repeating: 0, count: LinkDraft.maxThumbnailBytes + 1), width: 1, height: 1)] {
            try expect(!small.valid && card.pictured(small).thumbnail == nil, "oversize or invalid thumbnails leave the metadata intact")
        }
    }

    @MainActor private final class Pipeline {
        var current: LinkDraft.Candidate? = candidate
        var state = LinkDraft.State()
        var pages = 0, pictures = 0
        var emitted: [LinkDraft.Card] = []
        var answer = page
        var failPage = false, failPicture = false, picturesAllowed = true
        var waiting: (() async throws -> Void)?
        var pageWaiting: (() async throws -> Void)?
        var onPage: (() -> Void)?, onPicture: (() -> Void)?, onCard: (() -> Void)?

        func authorize() -> LinkDraft.Ticket { state.authorize(current); return state.work(for: current)! }

        func run(_ ticket: LinkDraft.Ticket) async {
            let image: ((String) async throws -> LinkDraft.Thumbnail?)? = picturesAllowed ? { _ in
                self.pictures += 1
                self.onPicture?()
                if self.failPicture { throw Failed(description: "fake picture failure") }
                return thumbnail
            } : nil
            await LinkDraft.load(ticket, wait: { try await self.waiting?() }, page: { address in
                self.pages += 1
                self.onPage?()
                try await self.pageWaiting?()
                if self.failPage { throw Failed(description: "fake page failure") }
                return self.answer
            }, picture: image, wanted: { self.state.wants(ticket, current: self.current) }, receive: { card in
                self.emitted.append(card)
                self.state.receive(card, for: ticket, current: self.current)
                self.onCard?()
            })
            state.finish(ticket, current: current)
        }
    }

    private static func pipeline() async throws {
        let untouched = Pipeline()
        untouched.state.update(untouched.current)
        try expect(untouched.state.work(for: untouched.current) == nil && untouched.pages == 0 && untouched.pictures == 0, "detection/restore makes zero requests")
        let good = Pipeline()
        await good.run(good.authorize())
        try expect(good.pages == 1 && good.pictures == 1 && good.emitted.count == 2, "one consent loads metadata then its optional picture")
        try expect(good.state.sending(for: good.current)?.thumbnail == thumbnail, "the accepted thumbnail is part of the outgoing snapshot")
        let debounce = Pipeline()
        debounce.waiting = { debounce.current = make(other); debounce.state.update(debounce.current) }
        await debounce.run(debounce.authorize())
        try expect(debounce.pages == 0 && debounce.pictures == 0, "a link changed during debounce is never visited")
        let cancel = Pipeline()
        cancel.waiting = { try await Task.sleep(nanoseconds: LinkDraft.pause) }
        let ticket = cancel.authorize()
        let task = Task { await cancel.run(ticket) }
        await Task.yield()
        task.cancel()
        await task.value
        try expect(cancel.pages == 0 && cancel.pictures == 0, "Swift task cancellation interrupts the actual debounce sleep")
        let running = Pipeline()
        var started: CheckedContinuation<Void, Never>?, unblock: CheckedContinuation<Void, Never>?
        running.pageWaiting = {
            await withCheckedContinuation { continuation in
                unblock = continuation
                started?.resume()
            }
        }
        let inFlight = running.authorize()
        var inFlightTask: Task<Void, Never>?
        await withCheckedContinuation { continuation in
            started = continuation
            inFlightTask = Task { await running.run(inFlight) }
        }
        inFlightTask?.cancel()
        unblock?.resume()
        await inFlightTask?.value
        try expect(running.pages == 1 && running.pictures == 0 && running.emitted.isEmpty, "a native page call that outlives cancellation cannot publish a card or start image I/O")
        let late = Pipeline()
        late.onPage = { late.current = make(other) }
        await late.run(late.authorize())
        try expect(late.emitted.isEmpty && late.pictures == 0, "live text is rechecked before accepting a late page and before image I/O")
        let aba = Pipeline()
        aba.onPage = { aba.state.update(make(other)); aba.state.update(aba.current); aba.state.authorize(aba.current) }
        await aba.run(aba.authorize())
        try expect(aba.emitted.isEmpty && aba.pictures == 0, "a superseded request for the same URL stays cancelled")
        let dismiss = Pipeline()
        dismiss.onCard = { dismiss.state.dismiss(dismiss.current) }
        await dismiss.run(dismiss.authorize())
        try expect(dismiss.emitted.count == 1 && dismiss.pictures == 0 && dismiss.state.sending(for: dismiss.current) == nil, "dismissal after metadata prevents the image request")
        let pictureLate = Pipeline()
        pictureLate.onPicture = { pictureLate.current = make(other); pictureLate.state.update(pictureLate.current) }
        await pictureLate.run(pictureLate.authorize())
        try expect(pictureLate.emitted.count == 1 && pictureLate.state.sending(for: pictureLate.current) == nil, "a late image cannot restore a cleared card")
        let sparing = Pipeline()
        sparing.picturesAllowed = false
        await sparing.run(sparing.authorize())
        try expect(sparing.pages == 1 && sparing.pictures == 0 && sparing.emitted.count == 1, "data-saving mode can stop before image fetching")
        let failedImage = Pipeline()
        failedImage.failPicture = true
        await failedImage.run(failedImage.authorize())
        try expect(failedImage.state.sending(for: failedImage.current)?.title == "Generated title", "a broken image preserves the usable card")
        let failedPage = Pipeline()
        failedPage.failPage = true
        await failedPage.run(failedPage.authorize())
        try expect(failedPage.state.presentation(for: failedPage.current) == .unavailable && failedPage.pictures == 0, "a broken page leaves explicit retry and a plain-text fallback")
        let unsafe = Pipeline()
        unsafe.answer["picture"] = "file:///generated/private"
        await unsafe.run(unsafe.authorize())
        try expect(unsafe.emitted.count == 1 && unsafe.pictures == 0, "a non-web picture is never handed to the loader")
    }
}
