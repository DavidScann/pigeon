import Foundation

/// An outgoing link preview. Detection and consent are local; only load may ask for a page.
enum LinkDraft {
    static let pause: UInt64 = 500_000_000
    static let maxThumbnailBytes = 1_048_576
    static let thumbnailEdge = 640

    struct Scope: Hashable, Sendable {
        let account, inbox, thread: String

        init?(account: String?, inbox: String, thread: String) {
            guard let account, !account.isEmpty, !inbox.isEmpty, !thread.isEmpty else { return nil }
            (self.account, self.inbox, self.thread) = (account, inbox, thread)
        }
    }

    /// Equality deliberately ignores the words around the first link. They go with the card at send time.
    struct Candidate: Hashable, Sendable {
        let scope: Scope
        let matched, address, host: String

        init?(text: String, scope: Scope?, encrypted: Bool, editing: Bool = false, mentions: Bool = false,
              carrying: Bool = false, active: Bool = true) {
            guard encrypted, !editing, !mentions, !carrying, active, let scope,
                  let matched = LinkDraft.first(text), let address = LinkDraft.address(matched),
                  let host = URLComponents(string: address)?.host else { return nil }
            (self.scope, self.matched, self.address, self.host) = (scope, matched, address, host)
        }
    }

    struct Thumbnail: Codable, Equatable, Sendable {
        let jpeg: Data
        let width, height: Int

        var valid: Bool { !jpeg.isEmpty && jpeg.count <= maxThumbnailBytes && width > 0 && height > 0
            && width <= thumbnailEdge && height <= thumbnailEdge }
    }

    /// A value snapshot, including the small picture, that can stay with a queued or retried send.
    struct Card: Codable, Equatable, Sendable {
        let matched, url, title, description: String
        var thumbnail: Thumbnail?

        var host: String { URLComponents(string: url)?.host ?? "" }

        init?(matched: String, page: [String: Any]) {
            guard let url = page["url"] as? String, LinkDraft.webAddress(url) != nil else { return nil }
            self.matched = matched
            self.url = url
            let title = LinkDraft.clean(page["title"] as? String ?? "", limit: 200)
            self.title = title.isEmpty ? URLComponents(string: url)?.host ?? "" : title
            description = LinkDraft.clean(page["description"] as? String ?? "", limit: 300)
        }

        func pictured(_ thumbnail: Thumbnail) -> Card {
            var copy = self
            if thumbnail.valid { copy.thumbnail = thumbnail }
            return copy
        }

        func fits(_ text: String, mentions: Bool) -> Bool {
            !mentions && LinkDraft.first(text) == matched && !title.isEmpty && LinkDraft.webAddress(url) != nil
        }

        /// The Rust LinkCard has no host field. Its optional picture is a local JPEG path.
        func fields(picture: String? = nil) -> [String: Any] {
            var fields: [String: Any] = ["matched": matched, "url": url, "title": title, "description": description]
            if let picture, let thumbnail, thumbnail.valid {
                fields["picture"] = picture
                fields["width"] = thumbnail.width
                fields["height"] = thumbnail.height
            }
            return fields
        }
    }

    struct Ticket: Hashable, Sendable {
        fileprivate let id = UUID()
        let candidate: Candidate
        fileprivate init(_ candidate: Candidate) { self.candidate = candidate }
    }

    enum Presentation: Equatable {
        case offer, loading, unavailable, card(Card)
    }

    struct State {
        private var candidate: Candidate?
        private var ticket: Ticket?
        private var card: Card?
        private var loading = false, dismissed = false, failed = false

        mutating func update(_ next: Candidate?) {
            guard next != candidate else { return }
            candidate = next
            ticket = nil
            card = nil
            (loading, dismissed, failed) = (false, false, false)
        }

        /// Called only by the Add/Try preview button, never by typing, pasting or restoring a draft.
        mutating func authorize(_ current: Candidate?) {
            update(current)
            guard let current else { return }
            ticket = Ticket(current)
            card = nil
            (loading, dismissed, failed) = (true, false, false)
        }

        mutating func dismiss(_ current: Candidate?) {
            update(current)
            ticket = nil
            card = nil
            (loading, dismissed, failed) = (false, true, false)
        }

        func work(for current: Candidate?) -> Ticket? {
            guard current != nil, current == candidate, loading else { return nil }
            return ticket
        }

        func wants(_ ticket: Ticket, current: Candidate?) -> Bool { work(for: current) == ticket }

        func presentation(for current: Candidate?) -> Presentation? {
            guard current != nil else { return nil }
            guard current == candidate else { return .offer }
            guard !dismissed else { return nil }
            if let card { return .card(card) }
            return loading ? .loading : failed ? .unavailable : .offer
        }

        /// The current input is checked again synchronously when Send is tapped.
        func sending(for current: Candidate?) -> Card? {
            guard current != nil, current == candidate, !dismissed else { return nil }
            return card
        }

        mutating func receive(_ card: Card, for ticket: Ticket, current: Candidate?) {
            guard wants(ticket, current: current), card.matched == ticket.candidate.matched else { return }
            self.card = card
        }

        mutating func finish(_ ticket: Ticket, current: Candidate?) {
            guard wants(ticket, current: current) else { return }
            (loading, failed) = (false, card == nil)
            self.ticket = nil
        }

        mutating func clear() { self = State() }
    }

    /// Both native calls block internally. Cancellation drops their results and stops the next call.
    /// Injected operations let host tests exercise the full consent/debounce pipeline without networking.
    @MainActor static func load(_ ticket: Ticket,
                               wait: () async throws -> Void = { try await Task.sleep(nanoseconds: pause) },
                               page: (String) async throws -> [String: Any],
                               picture: ((String) async throws -> Thumbnail?)? = nil,
                               wanted: () -> Bool, receive: (Card) -> Void) async {
        guard !Task.isCancelled, wanted() else { return }
        do {
            try await wait()
            guard !Task.isCancelled, wanted() else { return }
            let answer = try await page(ticket.candidate.address)
            guard !Task.isCancelled, wanted(), let card = Card(matched: ticket.candidate.matched, page: answer) else { return }
            receive(card)
            guard !Task.isCancelled, wanted(), let picture, let url = answer["picture"] as? String, webAddress(url) != nil else { return }
            if let small = try await picture(url), !Task.isCancelled, wanted() { receive(card.pictured(small)) }
        } catch {
            // A page or picture that cannot be read never holds up sending the text.
        }
    }

    /// The same text operation serves plain messages, replies, mentions and encrypted link shares.
    static func textFields(_ text: String, reply: String?, mentions: [[String: Any]], card: Card?, picture: String? = nil) -> [String: Any] {
        var fields: [String: Any] = ["text": text, "mentions": mentions]
        if let reply { fields["reply"] = reply }
        if let card, card.fits(text, mentions: !mentions.isEmpty) { fields["card"] = card.fields(picture: picture) }
        return fields
    }

    /// Android's first deliberate web link: http(s), www, or a host with a path, never bare prose or email.
    static func first(_ text: String) -> String? {
        guard text.contains("."), text.utf8.count <= 20_000 else { return nil }
        let before: Set<Character> = Set("(<[{\"'“‘«"), after: Set<Character> = Set(".,!?;:)>]}\"'”’»…")
        for token in text.split(whereSeparator: \.isWhitespace) {
            var word = token[...]
            while let head = word.first, before.contains(head) { word.removeFirst() }
            while let tail = word.last, after.contains(tail) {
                if tail == ")", word.contains("(") { break }
                word.removeLast()
            }
            let lower = word.lowercased()
            let explicit = lower.hasPrefix("https://") || lower.hasPrefix("http://")
            let start = explicit ? lower.dropFirst(lower.hasPrefix("https://") ? 8 : 7) : lower[...]
            let name = start.prefix { !"/?#:".contains($0) }
            guard !name.contains("@"), !name.contains(".."), let dot = name.lastIndex(of: "."),
                  dot != name.startIndex, name.index(after: dot) != name.endIndex else { continue }
            let suffix = name[name.index(after: dot)...]
            let www = name.hasPrefix("www.") && name.prefix(upTo: dot).count > 4
            let path = start.dropFirst(name.count).first == "/" && suffix.count >= 2 && suffix.allSatisfy(\.isLetter)
            guard explicit || www || path, address(String(word)) != nil else { continue }
            return String(word)
        }
        return nil
    }

    static func address(_ matched: String) -> String? {
        let lower = matched.lowercased()
        let url = lower.hasPrefix("http://") || lower.hasPrefix("https://") ? matched : "https://" + matched
        return webAddress(url)
    }

    /// Local spelling checks only. Rust validates public destinations, DNS and every redirect.
    private static func webAddress(_ raw: String) -> String? {
        let lower = raw.lowercased()
        guard raw.utf8.count <= 4_096, lower.hasPrefix("http://") || lower.hasPrefix("https://"),
              !raw.contains("\\"), !raw.unicodeScalars.contains(where: hidden),
              let parts = URLComponents(string: raw), let host = parts.host, host.contains("."),
              parts.user == nil, parts.password == nil, parts.url != nil else { return nil }
        return raw
    }

    private static func hidden(_ scalar: Unicode.Scalar) -> Bool {
        CharacterSet.whitespacesAndNewlines.contains(scalar) || CharacterSet.controlCharacters.contains(scalar)
            || [0xAD, 0x61C, 0x180E, 0xFEFF].contains(scalar.value)
            || (0x200B...0x200F).contains(scalar.value) || (0x202A...0x202E).contains(scalar.value)
            || (0x2060...0x2064).contains(scalar.value) || (0x2066...0x2069).contains(scalar.value)
    }

    private static func clean(_ text: String, limit: Int) -> String {
        let scalars = text.unicodeScalars.filter { !(0x202A...0x202E).contains($0.value) && !(0x2066...0x2069).contains($0.value) }
        let line = String(String.UnicodeScalarView(scalars)).components(separatedBy: .whitespacesAndNewlines.union(.controlCharacters)).filter { !$0.isEmpty }.joined(separator: " ")
        return line.count > limit ? String(line.prefix(limit)) + "…" : line
    }
}
