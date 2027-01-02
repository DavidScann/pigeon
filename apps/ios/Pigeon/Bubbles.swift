import AVFoundation
import MapKit
import SwiftUI

/// One row: who wrote it, what, and what became of it.
struct MessageRow: View, Equatable {
    @EnvironmentObject private var chat: Conversation
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var touches: Touches
    let line: Line, look: Look, group: Bool, latest: Bool
    /// Its time shows, because it was tapped.
    let shown: Bool
    let tap: (Message) -> Void

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.line == b.line && a.look == b.look && a.group == b.group && a.latest == b.latest && a.shown == b.shown
    }

    private var message: Message { line.message }

    var body: some View {
        VStack(alignment: message.own ? .trailing : .leading, spacing: 2) {
            if line.unread { divider }
            if let time = line.time { Text(time).font(.caption).foregroundStyle(look.groundInk).frame(maxWidth: .infinity).padding(.vertical, 8) }
            if message.event { event }
            else {
                if line.photos.isEmpty { Pulled(id: line.id) { bubble } } else { bubble }
                readers
            }
        }
        .frame(maxWidth: .infinity, alignment: message.own ? .trailing : .leading)
        .padding(.bottom, line.last ? 6 : 2)
        .background(chat.marked == line.id ? look.accent.opacity(0.18) : .clear, in: RoundedRectangle(cornerRadius: 12))
    }

    private var divider: some View {
        HStack(spacing: 8) { Rectangle().frame(height: 1).opacity(0.3); Text("Unread messages").font(.caption.bold()).fixedSize(horizontal: false, vertical: true); Rectangle().frame(height: 1).opacity(0.3) }
            .foregroundStyle(look.accent).padding(.vertical, 6)
    }

    private var event: some View {
        VStack(spacing: 8) {
            Text(message.body).font(.caption).foregroundStyle(look.groundInk).multilineTextAlignment(.center)
            if let poll = message.poll { PollCard(poll: poll, thread: message.thread, look: look) }
        }
        .frame(maxWidth: .infinity).padding(.vertical, 6)
    }

    private var bubble: some View {
        HStack(alignment: .bottom, spacing: 4) {
            if message.own { Spacer(minLength: 24) }
            else if line.last && group && !message.sender.isEmpty {
                Button { chat.sender = Person(["id": message.sender, "name": message.senderName ?? "Messenger user"]) } label: {
                    Face(person: message.sender, name: message.senderName ?? "", size: 28)
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityLabel("Options for " + (message.senderName ?? "sender"))
            }
            else if line.last { Face(person: message.sender, name: message.senderName ?? "", size: 28).frame(width: 44) }
            else { Color.clear.frame(width: 44, height: 1) }
            VStack(alignment: message.own ? .trailing : .leading, spacing: 2) {
                if group, !message.own, line.first, message.reply == nil, let name = message.senderName {
                    Text(name).font(.caption).foregroundStyle(look.groundInk).padding(.leading, 12)
                }
                if message.pinned, line.photos.isEmpty { Label("Pinned", systemImage: "pin.fill").font(.caption2).foregroundStyle(look.groundInk).padding(.horizontal, 12) }
                if !message.unsent && (message.forwarded || line.photos.contains(where: \.forwarded)) {
                    let mixed = line.photos.contains { !$0.forwarded }
                    Label(mixed ? "Includes forwarded messages" : "Forwarded", systemImage: "arrowshape.turn.up.right").font(.caption2).foregroundStyle(look.groundInk).padding(.horizontal, 12)
                }
                if let reply = message.reply { QuoteView(reply: reply, message: message, look: look) }
                MessageBody(line: line, look: look, tap: tap)
                // A reaction must never take a tap meant for playback, a link or a poll.
                // Share the status line and let the button determine its own height.
                if line.photos.isEmpty && !reacted.isEmpty {
                    HStack(spacing: 4) {
                        if message.own { reactions }
                        foot
                        if !message.own { reactions }
                    }
                } else { foot }
            }
            .background { if line.photos.isEmpty { Touches.Place(id: line.id, touches: touches) } }
            if !message.own { Spacer(minLength: message.kind.pictured || !line.photos.isEmpty ? 0 : 16) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(message.spoken)
    }

    /// The reactions with how many there are, or what was just chosen while that is on its way.
    private var reacted: String { Emoji.line(message.reactions ?? "", mine: message.mine, chosen: outbox.reactions[message.id]) }

    private var reactions: some View {
        Button { chat.people = message } label: {
            Text(reacted).font(.caption).lineLimit(1).foregroundStyle(Color.primary)
                .padding(.horizontal, 8).padding(.vertical, 4)
                .background(Color.incoming, in: Capsule())
                .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel("Reactions: \(reacted)")
    }

    @ViewBuilder private var foot: some View {
        let status = shown || (latest && message.readers.isEmpty) ? message.delivery : nil
        let words = [shown ? message.at.formatted(date: Calendar.current.isDateInToday(message.at) ? .omitted : .abbreviated, time: .shortened) : nil,
                     message.edited && !message.unsent ? "Edited" : nil, status].compactMap { $0 }
        if !words.isEmpty { Text(words.joined(separator: " · ")).font(.caption2).foregroundStyle(look.groundInk).padding(.horizontal, 12) }
    }

    private func readerName(_ reader: Message.Reader) -> String {
        reader.name ?? chat.info?.members.first { $0.id == reader.id }?.shown ?? ""
    }

    @ViewBuilder private var readers: some View {
        if !message.unsent && !message.readers.isEmpty {
            HStack(spacing: 4) {
                HStack(spacing: -4) {
                    ForEach(message.readers) { reader in Face(person: reader.id, name: readerName(reader), size: 16) }
                }
                if message.moreReaders > 0 { Text("+\(message.moreReaders)").font(.caption2).foregroundStyle(look.groundInk) }
            }
            .padding(.horizontal, 8).frame(maxWidth: .infinity, alignment: .trailing)
            .accessibilityElement(children: .ignore).accessibilityLabel(message.readerLabel(name: readerName))
        }
    }
}

/// What a message answers, above it. A tap goes there.
struct QuoteView: View {
    @Environment(\.jump) private var jump
    let reply: Message.Quote, message: Message, look: Look

    private var heading: String {
        let first = message.senderName?.split(separator: " ").first.map(String.init)
        let who = message.own ? "You" : first ?? "They"
        let whom = !reply.own ? reply.name ?? "someone" : message.own ? "yourself" : "you"
        return who + " replied to " + whom
    }

    var body: some View {
        Button { jump(reply.id) } label: {
            VStack(alignment: message.own ? .trailing : .leading, spacing: 2) {
                Label(heading, systemImage: "arrowshape.turn.up.left.fill")
                    .font(.caption2).foregroundStyle(look.groundInk).fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 6) {
                    QuoteThumbnail(thread: message.thread, id: reply.id)
                    Text(reply.text).font(.footnote).lineLimit(3).multilineTextAlignment(.leading).foregroundStyle(.secondary)
                }
                    .padding(.horizontal, 10).padding(.vertical, 6).background(Color.incoming.opacity(0.7), in: RoundedRectangle(cornerRadius: 14))
            }
            .frame(minHeight: 44)
        }
        .buttonStyle(.plain).padding(.top, 2).accessibilityHint("Shows the original message")
    }
}

/// The shape a bubble has among its neighbours.
struct BubbleShape: Shape {
    let own, first, last: Bool

    func path(in rect: CGRect) -> Path {
        let full = min(18, rect.height / 2, rect.width / 2), small = min(5, full)
        return UnevenRoundedRectangle(topLeadingRadius: own || first ? full : small, bottomLeadingRadius: own || last ? full : small,
            bottomTrailingRadius: !own || last ? full : small, topTrailingRadius: !own || first ? full : small, style: .continuous).path(in: rect)
    }
}

/// The ground of a bubble. A theme's gradient runs over the whole screen, and each bubble shows its part.
struct BubbleFill: View {
    let own: Bool, look: Look

    var body: some View {
        let stops = own ? look.own.colors : look.other?.colors ?? []
        if stops.count > 1 {
            GeometryReader { space in
                let place = space.frame(in: .global), height = UIScreen.main.bounds.height
                LinearGradient(colors: stops.map { Color(argb: $0) }, startPoint: .top, endPoint: .bottom).frame(height: height).offset(y: -place.minY)
            }
            .clipped()
        } else if let one = stops.first { Color(argb: one) } else { Color.incoming }
    }
}

/// The message itself, by its kind.
struct MessageBody: View {
    let line: Line, look: Look
    let tap: (Message) -> Void

    private var message: Message { line.message }
    private var ink: Color { message.own ? look.ownInk : look.otherInk }
    private var shape: BubbleShape { BubbleShape(own: message.own, first: line.first && message.reply == nil, last: line.last) }

    var body: some View {
        if message.unsent { note(message.own ? "You unsent a message" : (message.senderName ?? "They") + " unsent a message") }
        else if line.photos.count > 1 { PhotoGrid(photos: line.photos, tap: tap) }
        else if message.jumbo && DrawnFace.alone(message.body) { Image(uiImage: DrawnFace.image(message.body, 52)).accessibilityLabel(message.body).onTapGesture { tap(message) } }
        else if message.jumbo { Text(message.body).font(.system(size: 44 * (1 + 0.3 * CGFloat(message.large)))).onTapGesture { tap(message) } }
        else {
            switch message.kind {
            case .image, .camera, .video, .gif:
                VStack(alignment: message.own ? .trailing : .leading, spacing: 3) {
                    Tile(message: message).onTapGesture { tap(message) }
                    if !message.body.isEmpty { words }
                }
            case .sticker: StickerView(message: message, tapped: { tap(message) })
            case .voice, .audio: filled { VoiceBubble(message: message, ink: ink).padding(.horizontal, 8).padding(.vertical, 4) }
            case .document: filled { FileCard(message: message, ink: ink) }
            case .location, .liveLocation: PlaceCard(message: message)
            case .contact: if let contact = message.contact { filled { ContactCard(contact: contact, ink: ink) } } else { note(message.short) }
            case .poll: if let poll = message.poll { PollCard(poll: poll, thread: message.thread, look: look) } else { note(message.short) }
            case .oncePhoto, .onceVideo, .replayPhoto, .replayVideo:
                Button { tap(message) } label: {
                    filled { Label(message.kind == .oncePhoto || message.kind == .replayPhoto ? "View photo" : "View video", systemImage: "1.circle").padding(.horizontal, 12).padding(.vertical, 6).frame(minHeight: 44).foregroundStyle(ink) }
                }
                .buttonStyle(.plain)
            case .viewedPhoto, .viewedVideo, .viewOnce, .bumped, .invite, .other: note(message.short)
            case .text:
                VStack(alignment: message.own ? .trailing : .leading, spacing: 3) {
                    if !message.body.isEmpty { words }
                    if let card = message.card { LinkCard(card: card, message: message) }
                    if let poll = message.poll { PollCard(poll: poll, thread: message.thread, look: look) }
                }
            }
        }
    }

    private var words: some View {
        filled {
            TextStyle.Words(message, ink: ink).foregroundStyle(ink).tint(message.own || look.other != nil ? ink : Color(.link))
                .padding(.horizontal, 12).padding(.vertical, 7)
        }
        .onTapGesture { tap(message) }
    }

    private func filled<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        content().background { BubbleFill(own: message.own, look: look) }.clipShape(shape).contentShape(shape)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.subheadline).italic().foregroundStyle(look.groundInk).padding(.horizontal, 13).padding(.vertical, 8)
            .overlay(shape.stroke(Color(.separator))).contentShape(shape).onTapGesture { tap(message) }
    }
}

// MARK: Text preparation

/// A task's complete input. Equal text can still name different people, or belong to another account.
struct BubbleTextInput: Hashable, Sendable {
    let account: Int
    let id, thread, body: String
    let mentions: [NSRange]
    let mentioned: [String]
    var detectsLinks = true

    /// Budget the retained source, attributes and slices together, including unusually long messages.
    var cost: Int { body.utf8.count * 4 + mentions.count * 96 + mentioned.reduce(0) { $0 + $1.utf8.count } + id.utf8.count + thread.utf8.count + 128 }

    func range(_ range: NSRange) -> Range<String.Index>? {
        let length = body.utf16.count
        guard range.location >= 0, range.length > 0, range.location <= length,
              range.length <= length - range.location else { return nil }
        return Range(range, in: body)
    }
}

/// Serial preparation keeps detection and the Rust bridge off the main actor, and coalesces duplicate rows.
actor BubbleTextCache<Value: Sendable> {
    private struct Entry { let value: Value, cost: Int; var used: UInt64 }
    private var entries: [BubbleTextInput: Entry] = [:]
    private var account: Int?, tick: UInt64 = 0, cost = 0
    private let countLimit, costLimit: Int

    init(countLimit: Int = 256, costLimit: Int = 2 * 1_024 * 1_024) {
        self.countLimit = countLimit; self.costLimit = costLimit
    }

    func value(for input: BubbleTextInput, make: @Sendable (BubbleTextInput) -> Value) throws -> Value {
        try Task.checkCancellation()
        // Generations only advance. An old row must never refill a newer account's cache.
        if let account, input.account < account { throw CancellationError() }
        if account != input.account { entries.removeAll(); cost = 0; account = input.account }
        tick &+= 1
        if var found = entries[input] {
            found.used = tick; entries[input] = found
            return found.value
        }
        let value = make(input)
        try Task.checkCancellation()
        let size = input.cost
        guard countLimit > 0, size <= costLimit else { return value }
        while entries.count >= countLimit || cost > costLimit - size {
            guard let oldest = entries.min(by: { $0.value.used < $1.value.used })?.key,
                  let removed = entries.removeValue(forKey: oldest) else { break }
            cost -= removed.cost
        }
        entries[input] = Entry(value: value, cost: size, used: tick); cost += size
        return value
    }
}

/// Text with its links, numbers and names marked, prepared once outside interactive rendering.
enum TextStyle {
    private static let cache = BubbleTextCache<[DrawnFace.Part]>()
    private static let finder = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue | NSTextCheckingResult.CheckingType.phoneNumber.rawValue
        | NSTextCheckingResult.CheckingType.address.rawValue)

    /// The address behind a name in a message. It never leaves the app.
    static func person(_ id: String) -> URL? { id.isEmpty || !id.allSatisfy { $0.isASCII && $0.isNumber } ? nil : URL(string: "\(scheme):" + id) }
    static func person(in url: URL) -> String? { url.scheme == scheme ? String(url.absoluteString.dropFirst(scheme.count + 1)) : nil }
    private static let scheme = "pigeon-person"

    struct Words: View {
        @Environment(\.textAccountGeneration) private var generation
        @Environment(\.dynamicTypeSize) private var typeSize
        private let id, thread, plain: String
        private let mentions: [NSRange], mentioned: [String], detectsLinks: Bool
        let ink: Color
        @State private var rendered: Rendered?

        private struct Request: Equatable { let input: BubbleTextInput, size: DynamicTypeSize, ink: Color }
        private struct Rendered { let request: Request, text: Text }

        init(_ message: Message, ink: Color) {
            id = message.id; thread = message.thread; plain = message.body
            mentions = message.mentions; mentioned = message.mentioned; detectsLinks = true; self.ink = ink
        }

        init(_ plain: String, ink: Color) {
            id = ""; thread = ""; self.plain = plain; mentions = []; mentioned = []; detectsLinks = false; self.ink = ink
        }

        var body: some View {
            let input = BubbleTextInput(account: generation, id: id, thread: thread, body: plain,
                                        mentions: mentions, mentioned: mentioned, detectsLinks: detectsLinks)
            let request = Request(input: input, size: typeSize, ink: ink)
            // Keep the same Text (and accessibility element) while detection finishes.
            let label = rendered.flatMap { $0.request == request ? $0.text : nil } ?? Text(verbatim: plain)
            return label.task(id: request, priority: .utility) {
                guard rendered?.request != request,
                      let parts = try? await TextStyle.cache.value(for: input, make: { TextStyle.marked($0) }),
                      !parts.isEmpty, !Task.isCancelled, generation == input.account else { return }
                rendered = Rendered(request: request, text: styled(parts, ink: ink, size: typeSize))
            }
        }
    }

    @MainActor private static func styled(_ parts: [DrawnFace.Part], ink: Color, size: DynamicTypeSize) -> Text {
        let parts = parts.map { part -> DrawnFace.Part in
            guard case .words(var words) = part else { return part }
            // A name can be tapped as a link can, but it keeps the current theme's text color.
            for run in words.runs where run.link.flatMap(person(in:)) != nil { words[run.range].swiftUI.foregroundColor = ink }
            return .words(words)
        }
        return DrawnFace.text(parts, size: size)
    }

    private static func marked(_ input: BubbleTextInput) -> [DrawnFace.Part] {
        let text = NSMutableAttributedString(string: input.body)
        let whole = NSRange(location: 0, length: text.length)
        if input.detectsLinks {
            finder?.enumerateMatches(in: input.body, options: [], range: whole) { match, _, _ in
                guard let match, let url = url(match, input.body) else { return }
                text.addAttribute(.link, value: url, range: match.range)
                text.addAttribute(.underlineStyle, value: NSUnderlineStyle.single.rawValue, range: match.range)
            }
        }
        var words = (try? AttributedString(text, including: \.uiKit)) ?? AttributedString(input.body)
        for (at, range) in input.mentions.enumerated() {
            guard let source = input.range(range),
                  let lower = AttributedString.Index(source.lowerBound, within: words),
                  let upper = AttributedString.Index(source.upperBound, within: words) else { continue }
            // A semantic font follows Dynamic Type without rerunning data detection.
            words[lower..<upper].swiftUI.font = .headline
            if at < input.mentioned.count, let url = person(input.mentioned[at]) { words[lower..<upper].link = url }
        }
        let parts = DrawnFace.parts(words, plain: input.body)
        // A plain message is already displayed. Cache that result without a second
        // layout pass or an attributed string in the view's state.
        if input.mentions.isEmpty, parts.count == 1, case .words = parts[0],
           !words.runs.contains(where: { $0.link != nil }) { return [] }
        return parts
    }

    private static func url(_ match: NSTextCheckingResult, _ text: String) -> URL? {
        if let url = match.url { return url }
        if let number = match.phoneNumber { return URL(string: "tel:" + number.filter { $0.isNumber || $0 == "+" }) }
        guard match.resultType == .address, let range = Range(match.range, in: text) else { return nil }
        var maps = URLComponents(string: "https://maps.apple.com/")
        maps?.queryItems = [URLQueryItem(name: "q", value: String(text[range]).replacingOccurrences(of: "\n", with: ", "))]
        return maps?.url
    }
}

// MARK: Pictures

/// A photo or video in a chat.
struct Tile: View {
    @EnvironmentObject private var media: Media
    @EnvironmentObject private var model: Model
    let message: Message
    /// Fills a square of this size; nil for its own shape.
    var square: CGFloat?
    /// The longer edge in a photo set's two-column gallery.
    var galleryEdge: CGFloat?
    @State private var image: UIImage?
    @State private var failed = false
    @State private var facts: Media.Facts?
    @State private var clip: URL?

    private var shown: UIImage? { image ?? media.cached(message, sharp: true) ?? media.cached(message) }
    private var moves: Bool { message.kind == .gif || facts?.gif == true }

    private var size: CGSize {
        if let square { return CGSize(width: square, height: square) }
        if let edge = galleryEdge {
            guard let shown, shown.size.width > 0, shown.size.height > 0 else { return CGSize(width: edge, height: edge) }
            let scale = edge / max(shown.size.width, shown.size.height)
            return CGSize(width: max(edge * 0.75, shown.size.width * scale), height: max(edge * 0.75, shown.size.height * scale))
        }
        guard let shown, shown.size.width > 0, shown.size.height > 0 else { return CGSize(width: 220, height: 220) }
        let scale = min(240 / shown.size.width, 320 / shown.size.height)
        return CGSize(width: max(90, shown.size.width * scale), height: max(60, shown.size.height * scale))
    }

    var body: some View {
        ZStack {
            Color.incoming
            if let clip, !model.sparing { Clip(file: clip) }
            else if let shown { if shown.images != nil { Moving(image: shown, fit: .scaleAspectFill) } else { Image(uiImage: shown).resizable().scaledToFill() } }
            else if model.sparing { Label("Load " + message.kind.words.lowercased(), systemImage: "arrow.down.circle").font(.caption).foregroundStyle(.secondary) }
            else if failed { Image(systemName: message.kind == .video ? "video.slash" : "photo").font(.title2).foregroundStyle(.secondary) }
            else { ProgressView() }
            if message.kind == .video && !moves && (shown != nil || !model.sparing) {
                Image(systemName: "play.fill").font(square == nil ? .title2 : .body).foregroundStyle(.white).padding(square == nil ? 14 : 10).background(.black.opacity(0.45), in: Circle())
            }
            DownloadProgress(meter: media.meter(for: message)) { part in
                if let part { ProgressView(value: part).progressViewStyle(.circular).tint(.white).padding(8).background(.black.opacity(0.4), in: Circle()) }
            }
        }
        .frame(width: size.width, height: size.height)
        .overlay(alignment: .bottomTrailing) {
            if message.kind == .video, let seconds = facts?.seconds, seconds > 0, !moves {
                Text(Words.clock(seconds)).font(.caption2.monospacedDigit().bold()).foregroundStyle(.white).padding(.horizontal, 6).padding(.vertical, 2)
                    .background(.black.opacity(0.5), in: Capsule()).padding(6)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: square == nil ? 18 : 6, style: .continuous))
        .contentShape(Rectangle())
        .task(id: "\(message.id) \(media.version)") { await load() }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(message.kind.words + (message.senderName.map { " from " + $0 } ?? "")).accessibilityAddTraits(.isButton)
        .accessibilityHint(model.sparing ? "Tap to load" : "Open in viewer")
    }

    private func load() async {
        if image == nil, let small = await media.still(message) { image = small }
        guard !Task.isCancelled else { return }
        if facts == nil { facts = await media.facts(message) }
        guard !Task.isCancelled else { return }
        if moves, let file = await media.file(message, quiet: true, automatic: true) {
            if ["gif", "webp"].contains(file.pathExtension) { image = await media.sharp(message) ?? shown }
            else { clip = file }
        }
        else if message.kind == .image || message.kind == .camera, let sharp = await media.sharp(message) { image = sharp }
        failed = shown == nil
    }
}

/// Photos sent together, with the first in front and a page for every picture of a pile.
struct PhotoGrid: View {
    @Environment(\.layoutDirection) private var direction
    @EnvironmentObject private var chat: Conversation
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var touches: Touches
    let photos: [Message]
    let tap: (Message) -> Void
    @State private var browsing = false

    private var layout: PhotoLayout { PhotoLayout(count: photos.count, own: photos.first?.own ?? false) }

    var body: some View {
        Group {
            if layout.stacked, let front = photos.first {
                Pulled(id: front.id) {
                    Button { browsing = true } label: { cards.contentShape(Rectangle()) }
                        .buttonStyle(.plain)
                        .accessibilityLabel(PhotoRuns.title(photos))
                        .accessibilityHint("Shows every photo and video in this set")
                        .accessibilityIdentifier("photo-set-pile-" + front.id)
                }
                .background(Touches.Place(id: front.id, touches: touches))
            } else { cards }
        }
        .fullScreenCover(isPresented: $browsing) { PhotoSetPage(photos: photos) }
    }

    private var cards: some View {
        ZStack(alignment: .topLeading) {
            ForEach(layout.cards, id: \.index) { card in
                let photo = photos[card.index]
                Group {
                    if layout.stacked {
                        picture(photo, at: card.index).allowsHitTesting(false).accessibilityHidden(true)
                    } else {
                        Pulled(id: photo.id) {
                            picture(photo, at: card.index).onTapGesture { tap(photo) }
                        }
                        .background(Touches.Place(id: photo.id, touches: touches))
                    }
                }
                .rotationEffect(.degrees(card.angle))
                .offset(x: CGFloat(card.x) * (direction == .rightToLeft ? -1 : 1), y: CGFloat(card.y)).zIndex(Double(-card.index))
            }
        }
        .frame(width: CGFloat(layout.width), height: CGFloat(layout.height), alignment: .topLeading)
        .overlay(alignment: .bottomTrailing) {
            if layout.stacked {
                Text(PhotoRuns.title(photos)).font(.caption.bold()).foregroundStyle(.white).padding(.horizontal, 10).padding(.vertical, 5)
                    .background(.black.opacity(0.65), in: Capsule()).padding(8).allowsHitTesting(false)
            }
        }
    }

    private func picture(_ photo: Message, at index: Int) -> some View {
        Tile(message: photo, square: CGFloat(PhotoLayout.edge))
            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
            .overlay(alignment: .topLeading) {
                if photo.pinned {
                    Image(systemName: "pin.fill").font(.caption).foregroundStyle(.white).padding(7)
                        .background(.black.opacity(0.5), in: Circle()).padding(6).accessibilityLabel("Pinned")
                }
            }
            .overlay(alignment: .bottomTrailing) {
                let reacted = Emoji.line(photo.reactions ?? "", mine: photo.mine, chosen: outbox.reactions[photo.id])
                if !reacted.isEmpty, !layout.stacked || index == 0 {
                    Button { chat.people = photo } label: {
                        Text(reacted).font(.caption).lineLimit(1).foregroundStyle(Color.primary).padding(.horizontal, 7).padding(.vertical, 3)
                            .background(Color.incoming, in: Capsule())
                            .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).padding(6).accessibilityLabel("Reactions: \(reacted)")
                }
            }
            .accessibilityLabel(PhotoRuns.position(photo, at: index, count: photos.count) + (photo.senderName.map { ". From " + $0 } ?? ""))
            .accessibilityIdentifier("photo-set-tile-" + photo.id)
    }
}

struct StickerView: View {
    @EnvironmentObject private var media: Media
    @EnvironmentObject private var model: Model
    let message: Message
    /// In the sticker picker the parent button sends a sticker, so it needs a visible preview.
    var tapped: (() -> Void)?
    @State private var image: UIImage?
    @State private var requested = false
    @State private var failed = false
    @State private var loading = false

    private var shown: UIImage? { image ?? media.cached(message, sharp: true) ?? media.cached(message) }
    private var held: Bool { tapped != nil && model.sparing && !requested && media.cached(message, sharp: true) == nil }

    var body: some View {
        Group {
            if let tapped {
                Button {
                    if held || failed {
                        guard !loading else { return }
                        Task { await load(automatic: false) }
                    } else { tapped() }
                } label: { picture }
                .buttonStyle(.plain).accessibilityLabel(held || failed ? "Load sticker" : "Sticker")
            } else { picture }
        }
        .task(id: media.version) { await load(automatic: tapped != nil) }
    }

    private var picture: some View {
        ZStack {
            if let shown { Moving(image: shown) }
            if loading && shown == nil { ProgressView() }
            else if held || failed {
                Label(held ? "Load sticker" : "Retry", systemImage: "arrow.down.circle").font(.caption)
                    .padding(8).background(.regularMaterial, in: Capsule())
            }
        }
        .frame(width: 130, height: 130).contentShape(Rectangle())
        .accessibilityElement(children: .ignore).accessibilityLabel("Sticker")
    }

    private func load(automatic: Bool) async {
        loading = true
        defer { loading = false }
        if image == nil { image = await media.still(message, automatic: automatic) }
        guard !Task.isCancelled else { return }
        if let sharp = await media.sharp(message, automatic: automatic) {
            image = sharp
            requested = true
        }
        failed = shown == nil
    }
}

/// A silent video that starts over, as a GIF does.
struct Clip: UIViewRepresentable {
    let file: URL

    final class Screen: UIView {
        override class var layerClass: AnyClass { AVPlayerLayer.self }
        var looper: AVPlayerLooper?
        var playing: URL?
        var back: NSObjectProtocol?

        func play(_ file: URL) {
            guard playing != file, let layer = layer as? AVPlayerLayer else { return }
            playing = file
            let player = AVQueuePlayer()
            player.isMuted = true
            player.preventsDisplaySleepDuringVideoPlayback = false
            looper = AVPlayerLooper(player: player, templateItem: AVPlayerItem(url: file))
            layer.player = player
            layer.videoGravity = .resizeAspectFill
            player.play()
            back = NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak player] _ in player?.play() }
        }

        deinit { if let back { NotificationCenter.default.removeObserver(back) } }
    }

    func makeUIView(context: Context) -> Screen { let screen = Screen(); screen.play(file); return screen }
    func updateUIView(_ screen: Screen, context: Context) { screen.play(file) }
}

// MARK: Cards

struct FileCard: View {
    @EnvironmentObject private var media: Media
    let message: Message, ink: Color
    @State private var facts: Media.Facts?
    @State private var loading = false

    var body: some View {
        Button(action: open) {
            HStack(spacing: 10) {
                ZStack {
                    Circle().fill(ink.opacity(0.16)).frame(width: 38, height: 38)
                    DownloadProgress(meter: media.meter(for: message)) { part in
                        if let part { ProgressView(value: part).progressViewStyle(.circular) }
                        else if loading { ProgressView().tint(ink) } else { Image(systemName: "doc.fill") }
                    }
                }
                VStack(alignment: .leading, spacing: 1) {
                    Text(name).font(.subheadline.bold()).lineLimit(2).multilineTextAlignment(.leading)
                    if let size = facts?.size, size > 0 { Text(Words.size(size)).font(.caption) }
                }
            }
            .foregroundStyle(ink).padding(.horizontal, 12).padding(.vertical, 9)
        }
        .buttonStyle(.plain)
        .task(id: media.version) { if facts == nil { facts = await media.facts(message) } }
        .accessibilityLabel("File, \(name)")
    }

    private var name: String { let said = facts?.name ?? ""; return !said.isEmpty ? said : message.body.isEmpty ? "File" : message.body }

    private func open() {
        guard !loading else { media.cancel(message); return }
        loading = true
        Task {
            if let file = await media.file(message) { Saving.preview(file) }
            loading = false
        }
    }
}

struct LinkCard: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    @Environment(\.openURL) private var openURL
    let card: Message.Card, message: Message
    @State private var image: UIImage?

    var body: some View {
        Button { if let url = URL(string: card.url), ["https", "http"].contains(url.scheme?.lowercased()) { openURL(url) } } label: {
            VStack(alignment: .leading, spacing: 0) {
                if let image {
                    Color.clear.aspectRatio(25.0 / 14, contentMode: .fit)
                        .overlay { Image(uiImage: image).resizable().scaledToFill() }.clipped()
                }
                VStack(alignment: .leading, spacing: 2) {
                    if !card.title.isEmpty { Text(card.title).font(.subheadline.bold()).lineLimit(2) }
                    if !card.subtitle.isEmpty { Text(card.subtitle).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
                    if !card.host.isEmpty { Text(card.host).font(.caption2).foregroundStyle(.secondary) }
                }
                .padding(.horizontal, 12).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading)
            }
            .multilineTextAlignment(.leading).frame(idealWidth: 250, maxWidth: 250).background(Color.incoming).clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain)
        .task(id: media.version) {
            guard card.picture, image == nil, !model.sparing else { return }
            let to = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: to) }
            if (try? await model.ask("card_picture", ["message": message.id, "to": to.path], in: message.thread, slow: true)) != nil { image = await Pictures.load(to, edge: 800) }
        }
    }
}

struct PlaceCard: View {
    @Environment(\.colorScheme) private var scheme
    let message: Message
    @State private var map: UIImage?

    var body: some View {
        Button(action: open) {
            VStack(alignment: .leading, spacing: 0) {
                ZStack {
                    Color(.secondarySystemBackground)
                    if let map { Image(uiImage: map).resizable().scaledToFill() }
                    Image(systemName: "mappin.circle.fill").font(.largeTitle).foregroundStyle(.white, .red)
                }
                .aspectRatio(25.0 / 13, contentMode: .fit).clipped()
                VStack(alignment: .leading, spacing: 2) {
                    Text(message.place.flatMap { $0.name.isEmpty ? nil : $0.name } ?? message.kind.words).font(.subheadline.bold()).lineLimit(2)
                    if let address = message.place?.address, !address.isEmpty { Text(address).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
                }
                .padding(.horizontal, 12).padding(.vertical, 8)
            }
            .frame(idealWidth: 250, maxWidth: 250, alignment: .leading).multilineTextAlignment(.leading).background(Color.incoming).clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain).disabled(message.place == nil)
        .task(id: scheme) {
            guard let place = message.place else { return }
            let options = MKMapSnapshotter.Options()
            options.region = MKCoordinateRegion(center: .init(latitude: place.latitude, longitude: place.longitude), latitudinalMeters: 700, longitudinalMeters: 700)
            options.size = CGSize(width: 250, height: 130)
            options.traitCollection = UITraitCollection(userInterfaceStyle: scheme == .dark ? .dark : .light)
            map = try? await MKMapSnapshotter(options: options).start().image
        }
    }

    private func open() {
        guard let place = message.place else { return }
        let item = MKMapItem(placemark: MKPlacemark(coordinate: .init(latitude: place.latitude, longitude: place.longitude)))
        item.name = place.name.isEmpty ? "Location" : place.name
        item.openInMaps()
    }
}

struct ContactCard: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var chat: Conversation
    @Environment(\.scenePhase) private var scene
    let contact: Message.Contact, ink: Color
    @State private var receivedContact = ReceivedContact.State()
    @State private var ownsContactEditor = false

    private var scope: ReceivedContact.Scope? { ReceivedContact.Scope.current(model, foreground: scene == .active) }
    private var draft: ReceivedContact { ReceivedContact(name: contact.name, phones: contact.phones, emails: contact.mails) }
    private var editor: Binding<ReceivedContact.Presentation?> {
        Binding { receivedContact.presentation } set: { if $0 == nil { receivedContact.cancel() } }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label(contact.name.isEmpty ? "Contact" : contact.name, systemImage: "person.crop.circle.fill").font(.subheadline.bold())
            ForEach(contact.phones, id: \.self) { phone in
                if let url = URL(string: "tel:" + phone.filter { $0.isNumber || $0 == "+" }) { Link(phone, destination: url).font(.footnote).underline() }
            }
            ForEach(contact.mails, id: \.self) { mail in if let url = URL(string: "mailto:" + mail) { Link(mail, destination: url).font(.footnote).underline() } }
            Button {
                guard !chat.editingContact, receivedContact.begin(draft, in: scope) else { return }
                ownsContactEditor = true
                chat.editingContact = true
            } label: { Label("Add to Contacts", systemImage: "person.badge.plus").font(.footnote.weight(.semibold)).frame(minHeight: 44).contentShape(Rectangle()) }
                .buttonStyle(.plain)
                .disabled(scope == nil || draft.isEmpty || chat.editingContact)
                .accessibilityIdentifier("received-contact-add")
        }
        .foregroundStyle(ink).tint(ink).padding(.horizontal, 13).padding(.vertical, 9)
        .sheet(item: editor, onDismiss: { endContactEditor() }) { presentation in
            ReceivedContactEditor(presentation: presentation, allowed: { presentation.scope == scope }, finished: { receivedContact.finish($0) })
                .tint(Color.pigeon)
                .interactiveDismissDisabled()
                .privacySensitive()
                .onAppear { receivedContact.reconcile(scope) }
        }
        .onChange(of: scope) { receivedContact.reconcile($0) }
        .onChange(of: contact) { _ in receivedContact.cancel() }
        .onDisappear { receivedContact.cancel(); endContactEditor() }
    }

    private func endContactEditor() {
        // Another contact card leaving the lazy list must not clear this sheet's receipt guard.
        guard ownsContactEditor else { return }
        ownsContactEditor = false
        chat.editingContact = false
    }
}

struct PollCard: View {
    @EnvironmentObject private var model: Model
    let poll: Poll, thread: String, look: Look
    @State private var chosen: Set<Int>?
    @State private var busy = false
    /// The sheet where one votes is open.
    @State private var open = false
    @State private var adding = false
    @State private var option = ""
    /// Options whose voters are listed.
    @State private var listed: Set<Int> = []
    @FocusState private var typing: Bool

    private var mine: Set<Int> { Set(poll.options.filter(\.mine).map(\.id)) }
    private var now: Set<Int> { chosen ?? mine }
    private var people: String { poll.people == 1 ? "1 person voted" : "\(poll.people) people voted" }

    /// As short as in Messenger: up to three options with their bars, and a button for the sheet. It comes back with every vote.
    var body: some View {
        let some = poll.leading, rest = poll.options.count - some.count
        VStack(alignment: .leading, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(poll.question).font(.headline)
                if poll.people > 0 { Text(people).font(.footnote).foregroundStyle(.secondary) }
            }
            ForEach(some) { option in
                VStack(spacing: 6) {
                    HStack { Text(option.text).font(.subheadline); Spacer(minLength: 8); who(option) }
                    bar(option)
                }
                .accessibilityElement(children: .ignore).accessibilityLabel("\(option.text), \(votes(option.votes))")
            }
            if rest > 0 { Text(rest == 1 ? "1 more option" : "\(rest) more options").font(.footnote).foregroundStyle(.secondary) }
            Button { open = true } label: { Text(!poll.open ? "Details" : busy ? "Sending…" : mine.isEmpty ? "Vote" : "Change vote").bold().frame(maxWidth: .infinity, minHeight: 32) }
                .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(look.accent).disabled(busy)
        }
        .padding(12).frame(idealWidth: 280, maxWidth: 280).background(Color.incoming, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .sheet(isPresented: $open) { if !busy { chosen = nil }; (adding, option) = (false, "") } content: { sheet }
    }

    private var sheet: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                Text(poll.question).font(.headline).padding(.bottom, 4)
                if poll.open || poll.people > 0 {
                    Text([poll.people > 0 ? people : nil, poll.open ? "Select one or more" : nil].compactMap { $0 }.joined(separator: " · ")).font(.footnote).foregroundStyle(.secondary).padding(.bottom, 8)
                }
                ForEach(poll.options) { row($0) }
                if poll.open, adding {
                    HStack {
                        TextField("Option", text: $option).focused($typing).submitLabel(.done).onSubmit(add)
                        Button("Add", action: add).frame(minWidth: 44, minHeight: 44).disabled(busy)
                    }
                    .frame(minHeight: 44)
                } else if poll.open, poll.options.count < 100 {
                    Button("Add option") { adding = true; typing = true }.frame(minHeight: 44)
                }
            }
            .padding(16)
        }
        .tint(look.accent)
        .safeAreaInset(edge: .bottom) {
            if poll.open {
                Button { let sent = Array(now); send("vote", ["poll": poll.id, "options": sent], "Vote counted."); open = false } label: { Text(mine.isEmpty ? "Vote" : "Change vote").bold().frame(maxWidth: .infinity, minHeight: 36) }
                    .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(look.accent).disabled(busy || now == mine).padding(.horizontal, 16).padding(.vertical, 8).background(.bar)
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }

    private func add() {
        let words = option.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty, !busy else { return }
        (option, adding) = ("", false)
        send("add_option", ["poll": poll.id, "option": words], "Option added.")
    }

    /// An option in the sheet: the mark, the words over the bar, and who voted for it, listed under it when tapped.
    private func row(_ option: Poll.Option) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                Button { chosen = now.symmetricDifference([option.id]) } label: {
                    HStack(spacing: 12) {
                        if poll.open { Image(systemName: now.contains(option.id) ? "checkmark.square.fill" : "square").font(.title3).foregroundStyle(now.contains(option.id) ? look.accent : .secondary) }
                        Text(option.text).multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                    }
                    .frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain).disabled(!poll.open || busy)
                .accessibilityLabel("\(option.text), \(votes(option.votes))").accessibilityAddTraits(now.contains(option.id) ? .isSelected : [])
                if option.votes > 0 {
                    Button { listed.formSymmetricDifference([option.id]) } label: { who(option).frame(minWidth: 44, minHeight: 44, alignment: .trailing).contentShape(Rectangle()) }
                        .buttonStyle(.plain).disabled(option.voters.isEmpty).accessibilityLabel("Show who voted for \(option.text)")
                }
            }
            bar(option).padding(.leading, poll.open ? 34 : 0).padding(.bottom, 8)
            if listed.contains(option.id) {
                ForEach(Array(zip(option.voterIDs, option.voters)), id: \.0) { id, name in
                    HStack(spacing: 12) { Face(person: id, name: name, size: 28); Text(name).font(.subheadline) }.padding(.leading, 34).padding(.vertical, 4)
                }
            }
        }
    }

    private func who(_ option: Poll.Option) -> some View {
        HStack(spacing: 6) {
            HStack(spacing: -6) { ForEach(Array(zip(option.voterIDs, option.voters).prefix(3)), id: \.0) { id, name in Face(person: id, name: name, size: 20) } }
            if option.votes > 0 { Text("\(option.votes)").font(.footnote).foregroundStyle(.secondary) }
        }
    }

    /// Filled by the part of the voters who chose the option.
    private func bar(_ option: Poll.Option) -> some View {
        GeometryReader { space in
            Capsule().fill(Color.primary.opacity(0.13))
            Capsule().fill(look.accent).frame(width: option.votes == 0 ? 0 : max(4, space.size.width * Double(option.votes) / Double(max(1, poll.people)))).animation(.easeOut(duration: 0.24), value: option.votes)
        }
        .frame(height: 4)
    }

    private func votes(_ count: Int) -> String { count == 1 ? "1 vote" : "\(count) votes" }

    private func send(_ what: String, _ fields: [String: Any?], _ done: String) {
        busy = true
        Task {
            await Polls.send(model, what, fields, in: thread, done: done)
            busy = false
            if what == "vote" { chosen = nil }
        }
    }
}

enum Polls {
    /// Asks once and waits for the answer.
    @MainActor @discardableResult
    static func send(_ model: Model, _ what: String, _ fields: [String: Any?], in thread: String, done: String) async -> Bool {
        guard let request = (try? await model.ask(what, fields, in: thread))?["request"] as? Int else { Toast.say("Nothing was sent. This cannot be done right now."); return false }
        for _ in 0..<60 {
            try? await Task.sleep(nanoseconds: 500_000_000)
            switch (try? await model.ask("poll_state", ["request": request]))?.text("state") ?? "absent" {
            case "queued", "sent": continue
            case "done": Toast.say(done); await model.reload(); return true
            case "failed": Toast.say("Failed. Nothing changed."); return false
            default: Toast.say("Messenger has not confirmed this. Check the chat before trying again."); return false
            }
        }
        Toast.say("Messenger has not confirmed this. Check the chat before trying again.")
        return false
    }
}

// MARK: What is not a saved message

struct TypingRow: View {
    let names: [String], spot: Spot
    @State private var up = false

    var body: some View {
        HStack(alignment: .bottom, spacing: 4) {
            Face(chat: spot.id, name: spot.name, size: 28).frame(width: 44)
            VStack(alignment: .leading, spacing: 2) {
                if spot.group, let name = names.first(where: { !$0.isEmpty }) { Text(name).font(.caption).foregroundStyle(.secondary).padding(.leading, 12) }
                HStack(spacing: 4) {
                    ForEach(0..<3, id: \.self) { at in
                        Circle().frame(width: 7, height: 7).foregroundStyle(.secondary).offset(y: up ? -3 : 2)
                            .animation(.easeInOut(duration: 0.45).repeatForever().delay(Double(at) * 0.15), value: up)
                    }
                }
                .padding(.horizontal, 12).padding(.vertical, 10).background(Color.incoming, in: Capsule())
            }
            Spacer()
        }
        .padding(.bottom, 8).onAppear { up = true }
        .accessibilityElement(children: .ignore).accessibilityLabel("Typing…")
    }
}

/// A message on its way, or one that did not leave.
struct PendingRow: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.scenePhase) private var scene
    @Environment(\.dynamicTypeSize) private var typeSize
    let item: Outbox.Item, look: Look
    @State private var image: UIImage?
    @State private var asking = false
    private var waitingAction: PendingAction? { outbox.waitingActions(in: item.thread).first { $0.rowID == item.id } }
    private var dialogTitle: String {
        switch item.state {
        case .waiting: return "Waiting to send"
        case .sending: return "Sending…"
        case .unsure: return "This message may or may not have been sent."
        case .sent: return "Sent"
        case .failed: return "Not sent"
        }
    }

    var body: some View {
        let scope = PendingActionsViewScope(generation: model.accountGeneration, context: outbox.fileContext)
        VStack(alignment: .trailing, spacing: 2) {
            if let quote = item.replyText {
                Text(quote).font(.footnote).lineLimit(2).foregroundStyle(.secondary).padding(.horizontal, 10).padding(.vertical, 6)
                    .background(Color.incoming.opacity(0.7), in: RoundedRectangle(cornerRadius: 14))
            }
            HStack(spacing: 8) {
                if item.state == .failed || item.state == .unsure { Image(systemName: "exclamationmark.circle.fill").foregroundStyle(item.state == .failed ? .red : .orange) }
                content
            }
            switch item.state {
            case .waiting: Text(PendingActionsViewState.status(sendingAllowed: model.sendingAllowed)).font(.caption2).foregroundStyle(look.groundInk)
            case .sending: Text(item.part.map { "Sending… \(Int($0 * 100)) %" } ?? "Sending…").font(.caption2).foregroundStyle(look.groundInk)
            case .sent: Text("Sent").font(.caption2).foregroundStyle(look.groundInk)
            case .unsure: Text("May not have been sent").font(.caption2).foregroundStyle(.orange)
            case .failed: Text("Not sent. Tap to try again.").font(.caption2).foregroundStyle(.red)
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing).padding(.leading, 28).padding(.bottom, 4)
        .contentShape(Rectangle())
        .onTapGesture { tapped(scope) }
        .accessibilityElement(children: .combine).accessibilityAddTraits(.isButton)
        .accessibilityAction { tapped(scope) }
        .accessibilityHint(item.state == .failed ? "Tries sending this message again."
                           : waitingAction == nil ? "Shows outgoing message options." : "Shows options to cancel this queued action.")
        .confirmationDialog(dialogTitle, isPresented: $asking, titleVisibility: .visible) {
            if item.state == .unsure { Button("Send again") { if allowed(scope) { outbox.again(item) } } }
            if let action = waitingAction {
                Button("Cancel queued action", role: .destructive) {
                    guard allowed(scope) else { return }
                    if !outbox.cancelAction(action.id) { Toast.say("This action is no longer waiting.") }
                }
            } else if item.isAction && (item.state == .sending || item.state == .waiting) {
                Button("OK", role: .cancel) {}
            } else {
                Button(item.state == .sending || item.state == .waiting ? "Cancel sending" : "Remove from this screen", role: .destructive) { remove(scope) }
            }
        } message: {
            if item.isAction && item.state == .sending { Text("Sending has already started. This action can no longer be cancelled.") }
            else if waitingAction != nil { Text(PendingActionsViewState.lifetime) }
        }
        .task { if let file = item.file, file.kind.pictured || file.kind == .sticker { image = await Pictures.load(URL(fileURLWithPath: file.thumbnail ?? file.path), edge: 600) } }
    }

    private func allowed(_ scope: PendingActionsViewScope) -> Bool {
        scene == .active && scope.allows(generation: model.accountGeneration, context: outbox.fileContext,
                                        signedIn: model.account != nil, switching: model.accountBusy, hidden: model.hidden)
    }

    private func tapped(_ scope: PendingActionsViewScope) {
        guard allowed(scope) else { return }
        if item.state == .failed { outbox.again(item) } else { asking = true }
    }

    private func remove(_ scope: PendingActionsViewScope) {
        guard allowed(scope), let current = outbox.items.first(where: { $0.id == item.id }) else { return }
        // The dialog can outlive a transition from failed/unsure to a new queued attempt.
        guard !current.isAction || (current.state != .waiting && current.state != .sending) else { return }
        outbox.forget(current)
    }

    @ViewBuilder private var content: some View {
        let faded = item.state == .sent ? 1 : 0.65
        if let file = item.file, file.kind.pictured || file.kind == .sticker {
            VStack(alignment: .trailing, spacing: 3) {
                ZStack {
                    Color.incoming
                    if let image { Image(uiImage: image).resizable().scaledToFill() }
                    if file.kind == .video { Image(systemName: "play.fill").foregroundStyle(.white) }
                    if item.state == .sending || item.state == .waiting { ProgressView(value: item.part ?? 0).progressViewStyle(.circular).tint(.white) }
                }
                .frame(width: 200, height: image.map { min(300, max(80, 200 * $0.size.height / max(1, $0.size.width))) } ?? 200)
                .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous)).opacity(faded)
                if !file.caption.isEmpty { bubble(Text(file.caption)).opacity(faded) }
            }
        } else if let file = item.file, file.voice {
            bubble(
                HStack(spacing: 6) {
                    Image(systemName: "play.circle.fill").font(.title2)
                    let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: 6))
                    layout {
                        Bars(bars: Array(file.shape.dropFirst()), part: 0, color: look.ownInk).frame(minWidth: 44, idealWidth: 130, maxWidth: 130)
                        Text(Words.clock(Double(file.shape.first ?? 0))).font(.caption.monospacedDigit()).fixedSize()
                    }
                }
            ).opacity(faded)
        } else if let file = item.file { bubble(Label(file.name, systemImage: "doc.fill").font(.subheadline)).opacity(faded) }
        else if item.sticker != nil || item.copied != nil { bubble(Label("Sticker", systemImage: "face.smiling")).opacity(faded) }
        else if item.place != nil { bubble(Label("Location", systemImage: "location.fill")).opacity(faded) }
        else if DrawnFace.alone(item.text) { Image(uiImage: DrawnFace.image(item.text, 52)).accessibilityLabel(item.text).opacity(faded) }
        else if item.text.count <= 3 && item.text.allSatisfy(\.isEmoji) { Text(item.text).font(.system(size: item.size > 1 ? 40 + CGFloat(item.size) * 22 : 44)).opacity(faded) }
        else { bubble(TextStyle.Words(item.text, ink: look.ownInk)).opacity(faded) }
    }

    private func bubble(_ content: some View) -> some View {
        content.foregroundStyle(look.ownInk).padding(.horizontal, 12).padding(.vertical, 7)
            .background { BubbleFill(own: true, look: look) }.clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
    }
}
