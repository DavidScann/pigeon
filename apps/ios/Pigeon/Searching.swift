import SwiftUI

/// Something Messenger found that may not be saved here.
struct Hit: Identifiable, Equatable {
    let id, name, text: String
    let at: Date, count: Int, saved: Bool

    init(_ row: Row) {
        id = row.words("id") ?? row.text("thread")
        name = row.text("name")
        text = row.text("text")
        at = row.date("at")
        count = row.number("count")
        saved = row.flag("saved")
    }
}

private extension SearchKey {
    @MainActor init?(_ model: Model, thread: String = "", query: String = "", tab: Int? = nil, encrypted: Bool = false) {
        guard let account = model.account, !model.accountBusy, !model.hidden, !model.inbox.isEmpty else { return nil }
        self.init(account: account, inbox: model.inbox, thread: thread, query: Self.words(query),
                  generation: model.accountGeneration, session: model.session, tab: tab, encrypted: encrypted)
    }
}

@MainActor private func searchBridge(_ key: SearchKey, _ model: Model, current: @escaping () -> Bool) -> SearchBridge {
    SearchBridge(current: {
        model.isCurrentAccount(key.generation) && model.account == key.account && model.inbox == key.inbox
            && model.session == key.session && !model.hidden && current()
    }, online: { model.online && !key.encrypted }, ask: { operation, fields, thread in
        guard current(), model.isCurrentAccount(key.generation), model.account == key.account, model.inbox == key.inbox,
              model.session == key.session, !model.hidden else { throw CancellationError() }
        return try await model.ask(operation, fields.mapValues { Optional($0) }, in: thread)
    }, close: { operation, number, _ in
        _ = try? await Engine.ask(key.question(operation, [key.tab == nil ? "search" : "visit": number]))
    })
}

/// A failed page keeps its rows and cursor, so an explicit retry resumes at the same place.
private struct SearchSavedFooter: View {
    @ObservedObject var pages: SearchPages
    let key: SearchKey?

    var body: some View {
        if pages.shows(key) {
            if pages.failed { Button("Couldn’t load saved results. Try again.") { pages.retry() } }
            else if pages.busy { ProgressView().frame(maxWidth: .infinity) }
            else if pages.cursor != nil {
                ProgressView().frame(maxWidth: .infinity).task(id: pages.cursor) { pages.next() }
            }
        }
    }
}

@MainActor private func openSearch(_ target: SearchTarget, key: SearchKey?, model: Model, opening: SearchOpening,
                                  current: @escaping () -> Bool) {
    guard let key else { return }
    let bridge = searchBridge(key, model, current: current)
    opening.start(target, bridge) { target, row in
        guard let row else { Toast.say("Couldn’t load this message or chat."); return }
        let info = Info(row)
        let spot = Spot(id: target.thread, name: info.title, encrypted: info.encrypted, group: info.group, jump: target.message)
        if target.message == nil { model.way.append(.search(spot, query: target.query)) }
        else { model.leaveChat(); model.way.append(.chat(spot)) }
    }
}

/// Chats, then the messages saved here, then what Messenger finds.
struct SearchResults: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @StateObject private var server = SearchRemote()
    @StateObject private var saved = SearchPages()
    @StateObject private var opening = SearchOpening()
    @Binding var query: String

    private var key: SearchKey? { SearchKey(model, query: query) }
    private var messages: [Message] { saved.shows(key) ? saved.rows.map { Message($0, me: key?.account ?? "") } : [] }
    private var hits: [Hit] { server.shows(key) ? server.rows.map(Hit.init) : [] }
    private var canSearch: Bool { key?.canSearchServer == true && model.online && !opening.busy && !server.busy }

    var body: some View {
        let displayed = key
        Group {
            if SearchKey.words(query).isEmpty { recents } else {
                ChatPages(list: .chats, query: query, title: "Chats", empty: "No matching chats") { ChatLink(chat: $0, list: .chats) }
                Section("Messages") {
                    ForEach(messages) { message in
                        Button { open(message.thread, message.id, saved: true, from: displayed) } label: {
                            FoundRow(face: message.thread, name: model.chats.first { $0.id == message.thread }?.name ?? message.senderName ?? "Chat",
                                     text: (message.own ? "You: " : "") + message.body, at: message.at, query: SearchKey.words(query))
                        }
                        .disabled(opening.busy)
                    }
                    SearchSavedFooter(pages: saved, key: key)
                }
                Section("On Messenger") {
                    ForEach(hits) { hit in
                        Button { open(hit.id, nil, saved: true, from: displayed) } label: {
                            FoundRow(face: hit.id, name: hit.name, text: hit.count > 1 ? "\(hit.count) matched messages" : hit.text, at: hit.at, query: SearchKey.words(query))
                        }.disabled(opening.busy)
                    }
                    if server.shows(key) && server.busy { ProgressView().frame(maxWidth: .infinity) }
                    else if !server.shows(key) || !server.asked { Button("Search all messages") { search() }.disabled(!canSearch) }
                    else if server.phase == .failed { Button("Couldn’t search. Try again.") { server.retry() }.disabled(!canSearch) }
                    else if server.phase == .unsupported { Text("Server search isn’t available for this chat.").foregroundStyle(.secondary) }
                    else if hits.isEmpty && !server.more { Text("Nothing more found").foregroundStyle(.secondary) }
                    if server.shows(key) && server.more && !server.busy && server.phase != .failed {
                        Button("More") { server.next() }.disabled(!canSearch)
                    }
                }
                if saved.shows(key) && saved.loaded && !saved.failed && messages.isEmpty && hits.isEmpty {
                    Text("No matching messages on this device").foregroundStyle(.secondary).listRowSeparator(.hidden)
                }
            }
        }
        .disabled(model.accountBusy || model.hidden)
        .overlay { if opening.busy { ProgressView("Loading message…") } }
        .task(id: key) {
            saved.clear(); server.clear(); opening.clear()
            guard let key, !key.query.isEmpty else { return }
            let bridge = searchBridge(key, model) { self.key == key }
            await saved.start(key, bridge).value
        }
        .onSubmit(of: .search) { search() }
        .onDisappear { saved.clear(); server.clear(); opening.clear() }
    }

    @ViewBuilder private var recents: some View {
        let words = keep.saved.searches ?? []
        if !words.isEmpty {
            Section {
                ForEach(words, id: \.self) { word in Button { query = word } label: { Label(word, systemImage: "clock") }.tint(.primary) }
            } header: { HStack { Text("Recent searches"); Spacer(); Button("Clear") { keep.change { $0.searches = [] } }.font(.caption) } }
        }
    }

    private func search() {
        guard canSearch, let key else { return }
        keep.searched(key.query)
        server.start(key, searchBridge(key, model) { self.key == key })
    }

    private func open(_ thread: String, _ message: String?, saved: Bool, from displayed: SearchKey?) {
        guard let key = displayed, key == self.key else { return }
        if let message { guard messages.contains(where: { $0.thread == thread && $0.id == message }) else { return } }
        else { guard hits.contains(where: { $0.id == thread }) else { return } }
        keep.searched(key.query)
        openSearch(SearchTarget(thread: thread, message: message, query: key.query, saved: saved), key: key, model: model, opening: opening) { self.key == key }
    }
}

private struct FoundRow: View {
    var face: String?
    let name, text: String
    let at: Date, query: String

    var body: some View {
        HStack(spacing: 12) {
            if let face { Face(chat: face, name: name, size: 42) }
            VStack(alignment: .leading, spacing: 2) {
                HStack { Text(name).foregroundStyle(Color.primary).lineLimit(1); Spacer(); Text(Words.when(at)).font(.caption).foregroundStyle(.secondary) }
                Text(marked).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
            }
        }
    }

    /// The part around the first match, with every match bold.
    private var marked: AttributedString {
        var line = text.replacingOccurrences(of: "\n", with: " ")
        if let at = line.range(of: query, options: [.caseInsensitive, .diacriticInsensitive]), line.distance(from: line.startIndex, to: at.lowerBound) > 60 {
            line = "…" + line[line.index(at.lowerBound, offsetBy: -40)...]
        }
        var out = AttributedString(line), from = out.startIndex
        while !query.isEmpty, let found = out[from...].range(of: query, options: [.caseInsensitive, .diacriticInsensitive]) {
            out[found].foregroundColor = .primary
            out[found].inlinePresentationIntent = .stronglyEmphasized
            from = found.upperBound
        }
        return out
    }
}

/// Finds messages in one chat, including saved pages and exact server message hits.
struct ChatSearch: View {
    @EnvironmentObject private var model: Model
    @StateObject private var server = SearchRemote()
    @StateObject private var saved = SearchPages()
    @StateObject private var opening = SearchOpening()
    let spot: Spot
    private let initialQuery: String
    @State private var query: String

    init(spot: Spot, query: String = "") {
        self.spot = spot
        initialQuery = SearchKey.words(query)
        _query = State(initialValue: query)
    }

    private var key: SearchKey? { SearchKey(model, thread: spot.id, query: query, encrypted: spot.encrypted) }
    private var rows: [Message] { saved.shows(key) ? saved.rows.map { Message($0, me: key?.account ?? "") } : [] }
    private var hits: [Hit] {
        guard server.shows(key) else { return [] }
        let listed = Set(rows.map(\.id))
        return server.rows.map(Hit.init).filter { !listed.contains($0.id) }
    }
    private var canSearch: Bool { key?.canSearchServer == true && model.online && !opening.busy && !server.busy }

    var body: some View {
        let displayed = key
        List {
            ForEach(rows) { message in
                Button { open(message.id, saved: true, from: displayed) } label: {
                    FoundRow(name: message.own ? "You" : message.senderName ?? spot.name, text: message.body, at: message.at, query: SearchKey.words(query))
                }.disabled(opening.busy)
            }
            SearchSavedFooter(pages: saved, key: key)
            if key?.query.isEmpty == false && !spot.encrypted {
                Section("On Messenger") {
                    ForEach(hits) { hit in
                        Button { open(hit.id, saved: hit.saved, from: displayed) } label: {
                            FoundRow(name: hit.name.isEmpty ? spot.name : hit.name, text: hit.text, at: hit.at, query: SearchKey.words(query))
                        }.disabled(opening.busy || !hit.saved && !model.online)
                    }
                    if server.shows(key) && server.busy { ProgressView().frame(maxWidth: .infinity) }
                    else if !server.shows(key) || !server.asked { Button("Search all messages") { search() }.disabled(!canSearch) }
                    else if server.phase == .failed { Button("Couldn’t search. Try again.") { server.retry() }.disabled(!canSearch) }
                    else if server.phase == .unsupported { Text("Server search isn’t available for this chat.").foregroundStyle(.secondary) }
                    else if hits.isEmpty && !server.more { Text("Nothing more found").foregroundStyle(.secondary) }
                    if server.shows(key) && server.more && !server.busy && server.phase != .failed {
                        Button("More") { server.next() }.disabled(!canSearch)
                    }
                }
            }
        }
        .listStyle(.plain)
        .disabled(model.accountBusy || model.hidden)
        .overlay {
            if opening.busy { ProgressView("Loading message…") }
            else if rows.isEmpty && !saved.busy && !saved.failed && hits.isEmpty && (SearchKey.words(query).isEmpty || spot.encrypted) {
                Text(SearchKey.words(query).isEmpty ? "Search in conversation" : "No messages found").foregroundStyle(.secondary)
            }
        }
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search in conversation")
        .onSubmit(of: .search) { search() }
        .navigationTitle(spot.name).navigationBarTitleDisplayMode(.inline)
        .task(id: key) {
            saved.clear(); server.clear(); opening.clear()
            guard let key, !key.query.isEmpty else { return }
            let bridge = searchBridge(key, model) { self.key == key }
            await saved.start(key, bridge).value
            guard !Task.isCancelled, bridge.current(), key.query == initialQuery, canSearch,
                  !server.shows(key) || !server.asked else { return }
            server.start(key, bridge)
        }
        .onDisappear { saved.clear(); server.clear(); opening.clear() }
    }

    private func search() {
        guard canSearch, let key else { return }
        server.start(key, searchBridge(key, model) { self.key == key })
    }

    private func open(_ id: String, saved: Bool, from displayed: SearchKey?) {
        guard let key = displayed, key == self.key, rows.contains(where: { $0.id == id }) || hits.contains(where: { $0.id == id }) else { return }
        openSearch(SearchTarget(thread: spot.id, message: id, query: key.query, saved: saved), key: key, model: model, opening: opening) { self.key == key }
    }
}

/// The messages pinned in a chat.
struct PinsView: View {
    @EnvironmentObject private var model: Model
    let spot: Spot
    @State private var pins: [(id: String, message: Row?)]?

    var body: some View {
        List {
            ForEach(pins ?? [], id: \.id) { pin in
                Button {
                    model.leaveChat()
                    model.way.append(.chat(spot.showing(pin.id)))
                } label: { row(pin.message) }
                .swipeActions { Button("Unpin") { Task { await model.change("pin", ["message": pin.id, "pin": false], in: spot.id, done: "Unpinned") } }.tint(.orange) }
            }
        }
        .listStyle(.plain)
        .overlay { if pins == nil { ProgressView() } else if pins?.isEmpty == true { Text("No pinned messages").foregroundStyle(.secondary) } }
        .navigationTitle("Pinned messages").navigationBarTitleDisplayMode(.inline)
        .task(id: model.revision) {
            pins = ((try? await model.ask("pins", in: spot.id))?.rows("rows") ?? []).map { (id: $0.text("id"), message: $0.row("message")) }
        }
    }

    @ViewBuilder private func row(_ message: Row?) -> some View {
        if let message {
            let body = message.text("body"), kind = Kind(rawValue: message.text("kind")) ?? .other
            HStack {
                Face(person: message.text("sender"), name: message.words("sender_name") ?? "?", size: 36)
                VStack(alignment: .leading, spacing: 2) {
                    HStack { Text(message.text("sender") == model.account ? "You" : message.words("sender_name") ?? "Messenger user").bold(); Spacer(); Text(Words.when(message.date("at"))).font(.caption).foregroundStyle(.secondary) }
                    Text(body.isEmpty ? kind.words : body).lineLimit(3)
                }
            }
            .foregroundStyle(Color.primary)
        } else { Text("Not loaded yet").foregroundStyle(.secondary) }
    }
}

/// Photos, files and links of a chat.
struct SharedMedia: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    let spot: Spot
    @StateObject private var chat: Conversation
    @State private var tab = 0
    @StateObject private var saved = SearchPages()
    @StateObject private var server = SearchRemote()
    @StateObject private var opening = SearchOpening()
    @State private var viewed: Message?
    @State private var destination: (SearchKey, Spot)?
    private struct Load: Hashable { let key: SearchKey?; let revision: Int }

    private var key: SearchKey? { SearchKey(model, thread: spot.id, tab: tab, encrypted: spot.encrypted) }
    private var rows: [Message] { saved.shows(key) ? saved.rows.map { Message($0, me: key?.account ?? "") } : [] }
    private var far: [Row] {
        guard server.shows(key) else { return [] }
        let listed = Set(rows.map(\.id))
        return server.rows.filter { !listed.contains($0.text("id")) }
    }
    private var canAsk: Bool {
        saved.shows(key) && saved.loaded && !saved.failed && saved.cursor == nil && !spot.encrypted
            && model.online && !saved.busy && !server.busy && !opening.busy
    }

    init(spot: Spot) {
        self.spot = spot
        _chat = StateObject(wrappedValue: Conversation(spot))
    }

    var body: some View {
        let displayed = key
        VStack(spacing: 0) {
            Picker("", selection: $tab) { Text("Media").tag(0); Text("Files").tag(1); Text("Links").tag(2) }.pickerStyle(.segmented).padding()
            ScrollView {
                if tab == 0 {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 100, maximum: 180), spacing: 2)], spacing: 2) {
                        ForEach(rows) { message in
                            Button {
                                guard let displayed, displayed == key, rows.contains(where: { $0.id == message.id }) else { return }
                                viewed = message
                            } label: {
                                Color.clear.aspectRatio(1, contentMode: .fit).overlay { GeometryReader { space in Tile(message: message, square: space.size.width) } }.clipped()
                            }
                            .buttonStyle(.plain).accessibilityLabel(message.kind.words + ", " + Words.when(message.at))
                            .contextMenu { Button("Show in chat") { show(message, from: displayed) } }
                        }
                    }
                } else {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(rows) { message in
                            entry(message).contextMenu { Button("Show in chat") { show(message, from: displayed) } }
                            Divider()
                        }
                    }
                }
                SearchSavedFooter(pages: saved, key: key).padding()
                if saved.shows(key) && SearchMedia.offersOlder(loaded: saved.loaded, failed: saved.failed, cursor: saved.cursor, encrypted: spot.encrypted) { onServer }
            }
            .overlay {
                if opening.busy { ProgressView("Loading message…") }
                else if saved.shows(key) && saved.loaded && !saved.busy && !saved.failed && rows.isEmpty && far.isEmpty && !server.busy {
                    Text(tab == 0 ? "No photos or videos" : tab == 1 ? "No files" : "No links").foregroundStyle(.secondary).allowsHitTesting(false)
                }
            }
        }
        .disabled(model.accountBusy || model.hidden)
        .navigationTitle("Media, files & links").navigationBarTitleDisplayMode(.inline)
        .environmentObject(chat)
        .fullScreenCover(item: $viewed, onDismiss: returnToChat) { message in
            Viewer(start: message, chat: chat, among: rows,
                   reply: { select($0, from: displayed, reply: true) },
                   showInChat: { select($0, from: displayed, reply: false) })
        }
        .task { await chat.read(model, seen: false) }
        .task(id: Load(key: displayed, revision: model.revision)) {
            guard let key else { saved.clear(); server.clear(); opening.clear(); return }
            if !saved.shows(key) { server.clear(); opening.clear() }
            let bridge = searchBridge(key, model) { self.key == key }
            await saved.refresh(key, bridge)
            guard !Task.isCancelled, bridge.current(), model.online, !server.shows(key),
                  SearchMedia.startsAutomatically(loaded: saved.loaded, failed: saved.failed, cursor: saved.cursor, encrypted: spot.encrypted, count: saved.rows.count) else { return }
            server.start(key, bridge)
        }
        .onDisappear {
            server.clear(); opening.clear()
            if viewed == nil { saved.clear() }
        }
    }

    /// Wait for the full-screen viewer to dismiss before changing the navigation stack.
    private func select(_ message: Message, from source: SearchKey?, reply: Bool) {
        guard let source, source == key, message.thread == spot.id, rows.contains(where: { $0.id == message.id }),
              !reply || chat.canReply else { return }
        destination = (source, spot.showing(message.id, reply: reply))
    }

    private func show(_ message: Message, from source: SearchKey?) {
        select(message, from: source, reply: false)
        returnToChat()
    }

    private func returnToChat() {
        defer { destination = nil }
        guard let (source, target) = destination, source == key, model.way.last == .media(spot) else { return }
        model.leaveChat()
        model.way.append(.chat(target))
    }

    @ViewBuilder private func entry(_ message: Message) -> some View {
        if tab == 1 {
            Group { if message.kind == .voice || message.kind == .audio { VoiceBubble(message: message, ink: .primary) } else { FileCard(message: message, ink: .primary) } }
                .padding(.horizontal).padding(.vertical, 10)
        } else {
            ForEach(Self.links(message.body), id: \.self) { url in
                Button { if !model.follow(url) { UIApplication.shared.open(url) } } label: {
                    HStack {
                        Image(systemName: "link").frame(width: 36, height: 36).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 8))
                        VStack(alignment: .leading) { Text(url.host ?? "").foregroundStyle(Color.primary); Text(url.absoluteString).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                    }
                    .padding(.horizontal).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    static func links(_ text: String) -> [URL] {
        let finder = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue)
        return (finder?.matches(in: text, range: NSRange(text.startIndex..., in: text)) ?? []).compactMap(\.url).filter { $0.scheme == "https" || $0.scheme == "http" }
    }

    // MARK: What Messenger has and this device doesn't

    private var onServer: some View {
        let displayed = key
        return VStack(alignment: .leading, spacing: 0) {
            if !far.isEmpty { Text("On Messenger").font(.headline).padding() }
            ForEach(Array(far.enumerated()), id: \.offset) { _, row in
                Button { open(row, from: displayed) } label: {
                    HStack {
                        Image(systemName: tab == 0 ? "photo" : tab == 1 ? "doc" : "link").frame(width: 36, height: 36).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 8))
                        VStack(alignment: .leading) {
                            Text(row.words("name") ?? (Kind(rawValue: row.text("kind")) ?? .other).words).foregroundStyle(Color.primary).lineLimit(1)
                            Text(Words.when(row.date("at"))).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(opening.busy || !row.flag("saved") && !model.online && row.words("url") == nil)
            }
            if server.shows(key) && server.busy { ProgressView().frame(maxWidth: .infinity).padding() }
            else if server.shows(key) && server.phase == .failed {
                Button("Couldn’t load older results. Try again.") { server.retry() }.disabled(!canAsk).frame(maxWidth: .infinity).padding()
            } else if server.shows(key) && server.phase == .unsupported {
                Text("Older media isn’t available for this chat.").foregroundStyle(.secondary).padding()
            } else if !server.shows(key) || !server.asked || server.more {
                Button("Look for older ones") { ask() }.disabled(!canAsk).frame(maxWidth: .infinity).padding()
            }
        }
    }

    private func ask() {
        guard canAsk, let key else { return }
        if server.shows(key) && server.asked { server.next() }
        else { server.start(key, searchBridge(key, model) { self.key == key }) }
    }

    private func open(_ row: Row, from displayed: SearchKey?) {
        guard let key = displayed, key == self.key, let id = row.words("id"), far.contains(where: { $0.text("id") == id }) else { return }
        if let url = URL(string: row.text("url")), ["https", "http"].contains(url.scheme ?? "") { UIApplication.shared.open(url); return }
        openSearch(SearchTarget(thread: spot.id, message: id, query: "", saved: row.flag("saved")), key: key,
                   model: model, opening: opening) { self.key == key }
    }
}
