import Foundation

/// The native data detector is Apple-only. Its captured results exercise the unchanged URL mapping here.
struct TextCheckingMatch {
    enum Kind { case link, phoneNumber, address }
    let resultType: Kind
    var range = NSRange(location: 0, length: 0)
    var url: URL?
    var phoneNumber: String?
}

enum Engine {
    static var calls = 0
    static var positions: [Int] = []
    static func now(_ question: [String: Any]) -> [String: Any] {
        precondition(question["op"] as? String == "drawn")
        calls += 1
        return ["at": positions]
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    func next() -> Int { lock.lock(); defer { lock.unlock() }; count += 1; return count }
    var value: Int { lock.lock(); defer { lock.unlock() }; return count }
}

private final class Gate: @unchecked Sendable {
    private let condition = NSCondition()
    private var ready = false
    let started = Counter()
    func wait() {
        condition.lock(); defer { condition.unlock() }
        _ = started.next()
        while !ready { condition.wait() }
    }
    func release() { condition.lock(); ready = true; condition.broadcast(); condition.unlock() }
}

@main enum TextStyleTests {
    static func input(account: Int = 1, id: String = "m1", thread: String = "t1", text: String = "Hello Sam :3",
                      ranges: [NSRange] = [NSRange(location: 6, length: 3)], ids: [String] = ["123"], detectsLinks: Bool = true) -> BubbleTextInput {
        BubbleTextInput(account: account, id: id, thread: thread, body: text, mentions: ranges, mentioned: ids, detectsLinks: detectsLinks)
    }

    static func main() async throws {
        try await reuseAndInvalidation()
        try await boundedRetention()
        try await cancellationAndScheduling()
        unicodeAndLinks()
        urlMappings()
        print("Text preparation: cache reuse/invalidation, LRU/cost bounds, cancellation, off-main work, UTF-16 faces and link mappings passed")
    }

    static func reuseAndInvalidation() async throws {
        let cache = BubbleTextCache<Int>(), scans = Counter(), key = input()
        let make: @Sendable (BubbleTextInput) -> Int = { _ in
            precondition(!Thread.isMainThread, "Preparation must run away from interactive rendering")
            return scans.next()
        }
        try await withThrowingTaskGroup(of: Int.self) { group in
            for _ in 0..<100 { group.addTask { try await cache.value(for: key, make: make) } }
            for try await value in group { precondition(value == 1) }
        }
        precondition(scans.value == 1)
        // Source identity, edited text, mention ranges, mention IDs and pending/sent behavior all matter.
        let changes = [input(id: "m2"), input(thread: "t2"), input(text: "Hello Sam :v"),
                       input(ranges: [NSRange(location: 0, length: 5)]), input(ids: ["456"]),
                       input(ranges: []), input(ids: []), input(detectsLinks: false)]
        for changed in changes {
            precondition(changed != key)
            _ = try await cache.value(for: changed, make: make)
        }
        precondition(scans.value == 1 + changes.count)
        let hit = try await cache.value(for: key, make: make)
        precondition(hit == 1 && scans.value == 9)
        _ = try await cache.value(for: input(account: 2), make: make)
        do {
            _ = try await cache.value(for: key, make: make)
            preconditionFailure("An earlier account must never refill the current cache")
        } catch is CancellationError { }
        precondition(scans.value == 10)
        let current = try await cache.value(for: input(account: 2), make: make)
        precondition(current == 10 && scans.value == 10)
    }

    static func boundedRetention() async throws {
        let scans = Counter(), cache = BubbleTextCache<Int>(countLimit: 2), a = input(id: "a"), b = input(id: "b"), c = input(id: "c")
        let make: @Sendable (BubbleTextInput) -> Int = { _ in scans.next() }
        _ = try await cache.value(for: a, make: make)
        _ = try await cache.value(for: b, make: make)
        _ = try await cache.value(for: a, make: make)
        _ = try await cache.value(for: c, make: make)
        let stillA = try await cache.value(for: a, make: make)
        let reloadedB = try await cache.value(for: b, make: make)
        precondition(stillA == 1 && reloadedB == 4 && scans.value == 4)

        let bytes = BubbleTextCache<Int>(countLimit: 100, costLimit: a.cost + b.cost - 1)
        _ = try await bytes.value(for: a, make: make)
        _ = try await bytes.value(for: b, make: make)
        let last = scans.value
        _ = try await bytes.value(for: a, make: make)
        precondition(scans.value == last + 1, "Byte budget must evict even below the entry limit")
        let huge = input(text: String(repeating: "long message ", count: 10_000))
        _ = try await bytes.value(for: huge, make: make)
        _ = try await bytes.value(for: huge, make: make)
        let beforeHit = scans.value
        _ = try await bytes.value(for: a, make: make)
        precondition(scans.value == beforeHit, "Oversized messages must bypass retention without evicting reusable text")
        let none = BubbleTextCache<Int>(countLimit: 0)
        _ = try await none.value(for: a, make: make)
        let beforeUncached = scans.value
        _ = try await none.value(for: a, make: make)
        precondition(scans.value == beforeUncached + 1)
    }

    @MainActor static func cancellationAndScheduling() async throws {
        let cache = BubbleTextCache<Int>(), gate = Gate(), scans = Counter(), first = input(id: "first"), cancelled = input(id: "cancelled")
        let blocking = Task {
            try await cache.value(for: first) { _ in gate.wait(); return scans.next() }
        }
        while gate.started.value == 0 { await Task.yield() }
        // Reaching here on the main actor while preparation waits proves it cannot block UI actor work.
        let queued = Task { try await cache.value(for: cancelled) { _ in scans.next() } }
        queued.cancel()
        blocking.cancel()
        gate.release()
        for task in [queued, blocking] {
            do { _ = try await task.value; preconditionFailure("Cancelled work must not publish") }
            catch is CancellationError { }
        }
        precondition(scans.value == 1, "Queued cancelled work must not scan")
        let rerun = try await cache.value(for: first) { _ in scans.next() }
        precondition(rerun == 2, "Cancellation during preparation must not retain the result")
    }

    static func unicodeAndLinks() {
        let plain = "👨‍👩‍👧‍👦 e\u{301} :3 Sam :v, 끝"
        let ns = plain as NSString
        let cat = ns.range(of: ":3"), round = ns.range(of: ":v"), name = ns.range(of: "Sam")
        var words = AttributedString(plain)
        let lower = AttributedString.Index(String.Index(utf16Offset: name.location, in: plain), within: words)!
        let upper = AttributedString.Index(String.Index(utf16Offset: NSMaxRange(name), in: plain), within: words)!
        words[lower..<upper].link = TextStyle.person("123")
        Engine.positions = [cat.location, round.location]
        let parts = DrawnFace.parts(words, plain: plain)
        precondition(parts.count == 5 && joined(parts) == plain)
        precondition(parts.compactMap { if case .face(let signs) = $0 { return signs }; return nil } == [":3", ":v"])
        let links = parts.flatMap { part -> [URL] in
            if case .words(let text) = part { return text.runs.compactMap { $0.link } }; return []
        }
        precondition(links == [TextStyle.person("123")!], "Slicing must preserve mention links around emoji and combining characters")

        let input = input(text: plain, ranges: [], ids: [])
        precondition(input.range(name).map { String(plain[$0]) } == "Sam")
        for range in [NSRange(location: -1, length: 2), NSRange(location: 0, length: -1), NSRange(location: 0, length: 0),
                      NSRange(location: 1, length: 1), NSRange(location: Int.max, length: 4), NSRange(location: 2, length: Int.max)] {
            precondition(input.range(range) == nil, "Invalid UTF-16 ranges must not crash or style a different person")
        }
        Engine.positions = [-1, 1, Int.max, cat.location, cat.location, round.location]
        precondition(joined(DrawnFace.parts(words, plain: plain)) == plain)
        let catLower = AttributedString.Index(String.Index(utf16Offset: cat.location, in: plain), within: words)!
        let catUpper = AttributedString.Index(String.Index(utf16Offset: NSMaxRange(cat), in: plain), within: words)!
        words[catLower..<catUpper].link = URL(string: "https://example.invalid/")
        Engine.positions = [cat.location, round.location]
        let linkedFace = DrawnFace.parts(words, plain: plain)
        precondition(linkedFace.compactMap { if case .face(let signs) = $0 { return signs }; return nil } == [":v"],
                     "Replacing an inline face must never remove a tapped link")
        let calls = Engine.calls
        precondition(joined(DrawnFace.parts(AttributedString("Plain text"), plain: "Plain text")) == "Plain text")
        precondition(Engine.calls == calls, "Ordinary text must skip the Rust bridge")
    }

    static func joined(_ parts: [DrawnFace.Part]) -> String {
        parts.map { switch $0 { case .words(let text): return String(text.characters); case .face(let signs): return signs } }.joined()
    }

    static func urlMappings() {
        let web = URL(string: "https://example.invalid/path?q=1")!
        precondition(TextStyle.url(TextCheckingMatch(resultType: .link, url: web), "") == web)
        precondition(TextStyle.url(TextCheckingMatch(resultType: .phoneNumber, phoneNumber: "+1 (415) 555-0123"), "")?.absoluteString == "tel:+14155550123")
        let address = "Meet at 1 Infinite Loop\nCupertino, CA"
        let range = (address as NSString).range(of: "1 Infinite Loop\nCupertino, CA")
        let map = TextStyle.url(TextCheckingMatch(resultType: .address, range: range), address)!
        let query = URLComponents(url: map, resolvingAgainstBaseURL: false)!
        precondition(query.host == "maps.apple.com" && query.queryItems?.first?.value == "1 Infinite Loop, Cupertino, CA")
        for invalid in ["", "12x", "../1", "１２３"] { precondition(TextStyle.person(invalid) == nil) }
        precondition(TextStyle.person(in: TextStyle.person("123")!) == "123")
        precondition(TextStyle.person(in: web) == nil)
    }
}
