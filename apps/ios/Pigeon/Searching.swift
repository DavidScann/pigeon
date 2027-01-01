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

extension SearchKey {
    @MainActor init?(_ model: Model, thread: String = "", query: String = "", tab: Int? = nil, encrypted: Bool = false) {
        guard let account = model.account, !model.accountBusy, !model.hidden, !model.inbox.isEmpty else { return nil }
        self.init(account: account, inbox: model.inbox, thread: thread, query: Self.words(query),
                  generation: model.accountGeneration, session: model.session, tab: tab, encrypted: encrypted)
    }
}

@MainActor func searchBridge(_ key: SearchKey, _ model: Model, current: @escaping () -> Bool) -> SearchBridge {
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

/// Destination names and direct chat opens are resolved against this account's local inbox only.
@MainActor private func searchChatBridge(_ key: SearchKey, _ model: Model, current: @escaping () -> Bool) -> SearchBridge {
    let active = searchBridge(key, model, current: current).current
    return SearchBridge(current: active, online: { false }, ask: { operation, fields, thread in
        guard active(), operation == "info", fields.isEmpty else { throw CancellationError() }
        return try await Engine.ask(key.savedChatInfo(thread))
    }, close: { _, _, _ in })
}

/// A failed page keeps its rows and cursor, so an explicit retry resumes at the same place.
struct SearchSavedFooter: View {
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
                                  keep: Keep? = nil, listed: Spot? = nil,
                                  current: @escaping () -> Bool) {
    guard let key else { return }
    let bridge = target.direct ? searchChatBridge(key, model, current: current) : searchBridge(key, model, current: current)
    opening.start(target, bridge, remember: { thread in
        keep?.change { $0.recentChats = SearchChatHistory.adding(thread, to: $0.recentChats) }
    }) { target, row in
        guard let row else { Toast.say("Couldn’t load this message or chat."); return }
        let info = Info(row)
        let recent = SearchRecentChat(target.thread, info: row)
        let list = target.destination == .chat && listed?.id == target.thread ? listed : nil
        let spot = Spot(id: target.thread, name: recent?.name ?? info.title, encrypted: info.encrypted, group: info.group,
                        jump: target.message ?? list?.jump, firstUnread: list?.firstUnread)
        if target.message == nil && !target.direct { model.path.append(.search(spot, query: target.query)) }
        else { model.leaveChat(); model.path.append(.chat(spot)) }
    }
}

/// Chats, then the messages saved here, then what Messenger finds.
struct SearchResults: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @StateObject private var server = SearchRemote()
    @StateObject private var saved = SearchPages()
    @StateObject private var opening = SearchOpening()
    @StateObject private var recent = SearchRecents()
    @Binding var query: String

    private var key: SearchKey? { SearchKey(model, query: query) }
    private var messages: [Message] { saved.shows(key) ? saved.rows.map { Message($0, me: key?.account ?? "") } : [] }
    private var hits: [Hit] { server.shows(key) ? server.rows.map(Hit.init) : [] }
    private var canSearch: Bool { key?.canSearchServer == true && model.online && !opening.busy && !server.busy }
    private var recentRequest: SearchRecents.Request? {
        guard let key, key.query.isEmpty else { return nil }
        return SearchRecents.Request(key: key, chats: keep.saved.recentChats, revision: model.revision)
    }

    var body: some View {
        let displayed = key
        Group {
            if SearchKey.words(query).isEmpty { recents } else {
                ChatPages(list: .chats, query: query, title: "Chats", empty: "No matching chats") { chat in
                    ChatLink(chat: chat, list: .chats, searchOpen: { open(chat, from: displayed) }).disabled(opening.busy)
                }
                Section("Messages") {
                    ForEach(messages) { message in
                        Button { open(message.thread, message.id, saved: true, from: displayed) } label: {
                            FoundRow(face: message.thread, name: model.chats.first { $0.id == message.thread }?.name ?? message.senderName ?? "Chat",
                                     text: (message.own ? "You: " : "") + message.body, at: message.at, query: SearchKey.words(query))
                        }
                        .pigeonPhotoRow().disabled(opening.busy)
                    }
                    SearchSavedFooter(pages: saved, key: key)
                }
                Section("On Messenger") {
                    ForEach(hits) { hit in
                        Button { open(hit.id, nil, saved: true, from: displayed) } label: {
                            FoundRow(face: hit.id, name: hit.name, text: hit.count > 1 ? "\(hit.count) matched messages" : hit.text, at: hit.at, query: SearchKey.words(query))
                        }.pigeonPhotoRow().disabled(opening.busy)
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
        .task(id: recentRequest) {
            guard let request = recentRequest else { recent.clear(); return }
            await recent.start(request, searchChatBridge(request.key, model) { self.recentRequest == request })?.value
        }
        .onSubmit(of: .search) { search() }
        .onDisappear { saved.clear(); server.clear(); opening.clear(); recent.clear() }
    }

    @ViewBuilder private var recents: some View {
        let owner = key
        let request = recentRequest
        let chats = recent.shown(request)
        let words = keep.saved.searches ?? []
        if let request, !request.ids.isEmpty {
            Section {
                ForEach(chats) { chat in
                    HStack(spacing: 8) {
                        Button { openRecent(chat, from: request) } label: {
                            Label { Text(verbatim: chat.name) } icon: { Image(systemName: "clock.arrow.circlepath") }
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .accessibilityLabel("Open \(chat.name)")
                        .accessibilityIdentifier("search-recent-open-" + chat.id)
                        Button { forget(chat.id, from: request) } label: {
                            Image(systemName: "xmark").font(.subheadline)
                                .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                        }
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("Remove \(chat.name) from recent chats")
                        .accessibilityHint("Only removes this recent destination.")
                        .accessibilityIdentifier("search-recent-remove-" + chat.id)
                    }.buttonStyle(.plain).disabled(opening.busy).pigeonPhotoRow(vertical: 2)
                }
                if recent.busy || !recent.shows(request) { ProgressView().frame(maxWidth: .infinity) }
                else if chats.isEmpty { Text("No recent chats available").foregroundStyle(.secondary) }
            } header: {
                HStack {
                    Text("Recent chats"); Spacer()
                    Button {
                        guard self.recentRequest == request else { return }
                        keep.change { $0.recentChats = [] }
                    } label: { Text("Clear").frame(minWidth: 44, minHeight: 44) }
                    .font(.subheadline).disabled(opening.busy)
                    .accessibilityLabel("Clear recent chats").accessibilityIdentifier("search-recents-clear")
                }
            }
        }
        if let owner, !words.isEmpty {
            Section {
                ForEach(words, id: \.self) { word in
                    Button { guard self.key == owner else { return }; query = word } label: { Label(word, systemImage: "clock") }.tint(.primary)
                }
            } header: {
                HStack {
                    Text("Recent searches"); Spacer()
                    Button { guard self.key == owner else { return }; keep.change { $0.searches = [] } }
                        label: { Text("Clear").font(.subheadline).frame(minWidth: 44, minHeight: 44) }
                        .accessibilityLabel("Clear recent searches").accessibilityIdentifier("search-queries-clear")
                }
            }
        }
    }

    private func openRecent(_ chat: SearchRecentChat, from request: SearchRecents.Request) {
        guard recentRequest == request, recent.shown(request).contains(chat) else { return }
        openSearch(SearchTarget(thread: chat.id, message: nil, query: "", saved: true, destination: .recent),
                   key: request.key, model: model, opening: opening, keep: keep) { self.recentRequest == request }
    }

    private func forget(_ thread: String, from request: SearchRecents.Request) {
        guard recentRequest == request, recent.shown(request).contains(where: { $0.id == thread }) else { return }
        keep.change { $0.recentChats = SearchChatHistory.removing(thread, from: $0.recentChats) }
    }

    private func open(_ chat: Chat, from displayed: SearchKey?) {
        guard let key = displayed, key == self.key, !key.query.isEmpty else { return }
        keep.searched(key.query)
        openSearch(SearchTarget(thread: chat.id, message: nil, query: key.query, saved: true, destination: .chat),
                   key: key, model: model, opening: opening, keep: keep, listed: chat.listSpot) { self.key == key }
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
        openSearch(SearchTarget(thread: thread, message: message, query: key.query, saved: saved),
                   key: key, model: model, opening: opening, keep: keep) { self.key == key }
    }
}

private struct ResultHeading: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let name: String
    let at: Date

    var body: some View {
        PigeonLine {
            Text(name).font(.body.weight(.medium)).foregroundStyle(Color.primary)
                .lineLimit(typeSize >= .xxLarge ? nil : 1)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(Words.when(at)).font(.caption).foregroundStyle(.secondary).layoutPriority(1)
        }
    }
}

private struct FoundRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    var face: String?
    let name, text: String
    let at: Date, query: String

    var body: some View {
        HStack(spacing: 10) {
            if let face { Face(chat: face, name: name, size: 40) }
            VStack(alignment: .leading, spacing: 2) {
                ResultHeading(name: name, at: at)
                Text(marked).font(.subheadline).foregroundStyle(.secondary).lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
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
                }.pigeonPhotoRow(vertical: 8).disabled(opening.busy)
            }
            SearchSavedFooter(pages: saved, key: key)
            if key?.query.isEmpty == false && !spot.encrypted {
                Section("On Messenger") {
                    ForEach(hits) { hit in
                        Button { open(hit.id, saved: hit.saved, from: displayed) } label: {
                            FoundRow(name: hit.name.isEmpty ? spot.name : hit.name, text: hit.text, at: hit.at, query: SearchKey.words(query))
                        }.pigeonPhotoRow(vertical: 8).disabled(opening.busy || !hit.saved && !model.online)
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
        .pigeonList()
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
                    model.path.append(.chat(spot.showing(pin.id)))
                } label: { row(pin.message) }
                .pigeonPhotoRow(vertical: 8)
                .swipeActions { Button("Unpin") { Task { await model.change("pin", ["message": pin.id, "pin": false], in: spot.id, done: "Unpinned") } }.tint(.orange) }
            }
        }
        .pigeonList()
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
                    ResultHeading(name: message.text("sender") == model.account ? "You" : message.words("sender_name") ?? "Messenger user",
                                  at: message.date("at"))
                    Text(body.isEmpty ? kind.words : body).font(.subheadline).lineLimit(3)
                }
            }
            .foregroundStyle(Color.primary)
        } else { Text("Not loaded yet").foregroundStyle(.secondary) }
    }
}
