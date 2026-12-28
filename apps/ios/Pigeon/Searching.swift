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

/// One search of the messages on Messenger's side.
@MainActor final class ServerSearch: ObservableObject {
    @Published private(set) var hits: [Hit] = []
    @Published private(set) var busy = false
    @Published private(set) var more = false
    @Published private(set) var asked = false
    @Published private(set) var failed = false
    private var number: Int?
    private var work: Task<Void, Never>?

    func clear(_ model: Model) {
        work?.cancel()
        if let number { Task { _ = try? await model.ask("search_server_close", ["search": number]) } }
        (hits, busy, more, asked, failed, number) = ([], false, false, false, false, nil)
    }

    func start(_ words: String, in thread: String, _ model: Model) {
        clear(model)
        (asked, busy) = (true, true)
        work = Task {
            number = (try? await model.ask("search_server", ["query": words], in: thread))?["search"] as? Int
            await wait(thread, model)
        }
    }

    func next(in thread: String, _ model: Model) {
        guard let number, more, !busy else { return }
        busy = true
        work = Task {
            if (try? await model.ask("search_server_more", ["search": number], in: thread))?.flag("started") == true { await wait(thread, model) } else { busy = false }
        }
    }

    private func wait(_ thread: String, _ model: Model) async {
        guard let number else { (busy, failed) = (false, true); return }
        for _ in 0..<140 {
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else { return }
            guard let row = try? await model.ask("search_server_result", ["search": number], in: thread) else { break }
            if row.text("state") == "pending" { continue }
            var seen = Set<String>()
            hits = row.rows("rows").map(Hit.init).filter { seen.insert($0.id).inserted }
            (more, failed, busy) = (row.flag("more"), row.text("state") == "failed", false)
            return
        }
        (busy, failed) = (false, true)
    }
}

/// Chats, then the messages saved here, then what Messenger finds.
struct SearchResults: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @StateObject private var server = ServerSearch()
    @Binding var query: String
    @State private var chats: [Chat] = []
    @State private var messages: [Message] = []
    @State private var done = false

    var body: some View {
        Group {
            if query.trimmingCharacters(in: .whitespaces).isEmpty { recents } else {
                if !chats.isEmpty { Section("Chats") { ForEach(chats) { ChatLink(chat: $0, list: .chats) } } }
                if !messages.isEmpty {
                    Section("Messages") {
                        ForEach(messages) { message in
                            Button { open(message.thread, message.id) } label: {
                                FoundRow(face: message.thread, name: model.chats.first { $0.id == message.thread }?.name ?? message.senderName ?? "Chat",
                                         text: (message.own ? "You: " : "") + message.body, at: message.at, query: query)
                            }
                        }
                    }
                }
                Section("On Messenger") {
                    ForEach(server.hits) { hit in
                        Button { open(hit.id, nil) } label: { FoundRow(face: hit.id, name: hit.name, text: hit.count > 1 ? "\(hit.count) matched messages" : hit.text, at: hit.at, query: query) }
                    }
                    if server.busy { ProgressView().frame(maxWidth: .infinity) }
                    else if !server.asked { Button("Search all messages") { search() }.disabled(!model.online) }
                    else if server.failed { Button("Couldn’t search. Try again.") { search() } }
                    else if server.hits.isEmpty { Text("Nothing more found").foregroundStyle(.secondary) }
                    else if server.more { Button("More") { server.next(in: "", model) } }
                }
                if done && chats.isEmpty && messages.isEmpty && server.hits.isEmpty { Text("Nothing found on this device").foregroundStyle(.secondary).listRowSeparator(.hidden) }
            }
        }
        .task(id: query) {
            server.clear(model)
            done = false
            let words = query.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !words.isEmpty else { (chats, messages) = ([], []); return }
            try? await Task.sleep(nanoseconds: 180_000_000)
            guard !Task.isCancelled else { return }
            let found = await model.rows(.chats, query: words)?.rows ?? []
            let rows = (try? await model.ask("search", ["query": words, "limit": 40]))?.rows("rows").map { Message($0, me: model.account ?? "") } ?? []
            if !Task.isCancelled { (chats, messages, done) = (found, rows, true) }
        }
        .onSubmit(of: .search) { search() }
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
        let words = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty else { return }
        keep.searched(words)
        if model.online { server.start(words, in: "", model) }
    }

    private func open(_ thread: String, _ message: String?) {
        keep.searched(query.trimmingCharacters(in: .whitespacesAndNewlines))
        Task {
            guard let spot = await model.spot(thread, jump: message) else { Toast.say("This chat isn’t on this device yet."); return }
            model.way.append(message == nil && !query.isEmpty ? .search(spot) : .chat(spot))
        }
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

/// Finds messages in one chat.
struct ChatSearch: View {
    @EnvironmentObject private var model: Model
    @StateObject private var server = ServerSearch()
    let spot: Spot
    @State private var query = ""
    @State private var rows: [Message] = []
    @State private var more: String?

    var body: some View {
        List {
            ForEach(rows) { message in
                Button { open(message.id) } label: { FoundRow(name: message.own ? "You" : message.senderName ?? spot.name, text: message.body, at: message.at, query: query) }
            }
            if more != nil { ProgressView().frame(maxWidth: .infinity).task { await read(next: true) } }
            if !query.isEmpty && more == nil && !spot.encrypted {
                Section("On Messenger") {
                    ForEach(server.hits.filter { hit in !rows.contains { $0.id == hit.id } }) { hit in
                        Button { if hit.saved { open(hit.id) } else { Toast.say("This message isn’t on this device yet. Scroll up in the chat to load older ones.") } } label: {
                            FoundRow(name: hit.name.isEmpty ? spot.name : hit.name, text: hit.text, at: hit.at, query: query)
                        }
                    }
                    if server.busy { ProgressView().frame(maxWidth: .infinity) }
                    else if !server.asked { Button("Search all messages") { server.start(query, in: spot.id, model) }.disabled(!model.online) }
                    else if server.failed { Button("Couldn’t search. Try again.") { server.start(query, in: spot.id, model) } }
                    else if server.hits.isEmpty { Text("Nothing more found").foregroundStyle(.secondary) }
                    else if server.more { Button("More") { server.next(in: spot.id, model) } }
                }
            }
        }
        .listStyle(.plain)
        .overlay { if rows.isEmpty && more == nil && server.hits.isEmpty && (query.isEmpty || spot.encrypted) { Text(query.isEmpty ? "Search in conversation" : "No messages found").foregroundStyle(.secondary) } }
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search in conversation")
        .onSubmit(of: .search) { if !spot.encrypted, !query.isEmpty, model.online { server.start(query, in: spot.id, model) } }
        .navigationTitle(spot.name).navigationBarTitleDisplayMode(.inline)
        .task(id: query) {
            server.clear(model)
            if !query.isEmpty { try? await Task.sleep(nanoseconds: 180_000_000) }
            if !Task.isCancelled { await read(next: false) }
        }
        .onDisappear { server.clear(model) }
    }

    private func read(next: Bool) async {
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty else { (rows, more) = ([], nil); return }
        let page = try? await model.ask("search", ["query": query, "cursor": next ? more : nil, "limit": 40], in: spot.id)
        guard !Task.isCancelled else { return }
        let found = page?.rows("rows").map { Message($0, me: model.account ?? "") } ?? []
        rows = next ? rows + found.filter { one in !rows.contains { $0.id == one.id } } : found
        more = page?.words("cursor")
    }

    private func open(_ id: String) {
        var spot = spot
        spot.jump = id
        model.leaveChat()
        model.way.append(.chat(spot))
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
                    guard pin.message != nil else { Toast.say("That message isn’t on this device."); return }
                    var spot = spot
                    spot.jump = pin.id
                    model.leaveChat()
                    model.way.append(.chat(spot))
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
        } else { Text("This message isn’t on this device yet.").foregroundStyle(.secondary) }
    }
}

/// Photos, files and links of a chat.
struct SharedMedia: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    let spot: Spot
    @StateObject private var chat: Conversation
    @State private var tab = 0
    @State private var rows: [Message] = []
    @State private var more: String?
    @State private var busy = true
    @State private var viewed: Message?
    @State private var visit: Int?
    @State private var far: [Row] = []
    @State private var farMore = false
    @State private var farBusy = false

    init(spot: Spot) {
        self.spot = spot
        _chat = StateObject(wrappedValue: Conversation(spot))
    }

    var body: some View {
        VStack(spacing: 0) {
            Picker("", selection: $tab) { Text("Media").tag(0); Text("Files").tag(1); Text("Links").tag(2) }.pickerStyle(.segmented).padding()
            ScrollView {
                if tab == 0 {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 100, maximum: 180), spacing: 2)], spacing: 2) {
                        ForEach(rows) { message in
                            Button { viewed = message } label: {
                                Color.clear.aspectRatio(1, contentMode: .fit).overlay { GeometryReader { space in Tile(message: message, square: space.size.width) } }.clipped()
                            }
                            .buttonStyle(.plain).accessibilityLabel(message.kind.words + ", " + Words.when(message.at))
                        }
                    }
                } else { LazyVStack(alignment: .leading, spacing: 0) { ForEach(rows) { message in entry(message); Divider() } } }
                if more != nil { ProgressView().padding().task(id: more) { await read(next: true) } }
                else if !spot.encrypted { onServer }
            }
            .overlay { if busy { ProgressView() } else if rows.isEmpty && far.isEmpty && !farBusy { Text(tab == 0 ? "No photos or videos" : tab == 1 ? "No files" : "No links").foregroundStyle(.secondary) } }
        }
        .navigationTitle("Media, files & links").navigationBarTitleDisplayMode(.inline)
        .environmentObject(chat)
        .fullScreenCover(item: $viewed) { Viewer(start: $0, chat: chat, among: rows, reply: { _ in }) }
        .task { await chat.read(model, seen: false) }
        .task(id: tab) {
            (rows, more, busy, far, farMore, farBusy) = ([], nil, true, [], false, false)
            await read(next: false)
            busy = false
            if more == nil && !spot.encrypted && rows.count < 30 { await ask() }
        }
        .onDisappear { if let visit { Task { _ = try? await model.ask("media_server_close", ["visit": visit], in: spot.id) } }; visit = nil }
    }

    private func read(next: Bool) async {
        let page = try? await model.ask("gallery", ["tab": tab, "cursor": next ? more : nil, "limit": 60], in: spot.id)
        guard !Task.isCancelled else { return }
        let found = page?.rows("rows").map { Message($0, me: model.account ?? "") } ?? []
        rows = next ? rows + found.filter { one in !rows.contains { $0.id == one.id } } : found
        more = page?.words("cursor")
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
        VStack(alignment: .leading, spacing: 0) {
            if !far.isEmpty { Text("On Messenger").font(.headline).padding() }
            ForEach(Array(far.enumerated()), id: \.offset) { _, row in
                Button { if let url = URL(string: row.text("url")), url.scheme == "https" { UIApplication.shared.open(url) } else { Toast.say("Scroll up in the chat to load this.") } } label: {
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
            }
            if farBusy { ProgressView().frame(maxWidth: .infinity).padding() } else if farMore && !busy { Button("Look for older ones") { Task { await ask() } }.frame(maxWidth: .infinity).padding() }
        }
    }

    private func ask() async {
        guard model.online, !farBusy else { return }
        let list = tab
        farBusy = true
        defer { if list == tab { farBusy = false } }
        if visit == nil { visit = (try? await model.ask("media_server", in: spot.id))?["visit"] as? Int }
        guard let visit, (try? await model.ask("media_server_more", ["visit": visit, "list": list], in: spot.id))?.flag("started") == true else { return }
        for _ in 0..<130 {
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled, let row = try? await model.ask("media_server_result", ["visit": visit, "list": list], in: spot.id) else { return }
            if row.text("state") == "pending" { continue }
            guard list == tab else { return }
            (far, farMore) = (row.rows("rows"), row.flag("more"))
            return
        }
    }
}
