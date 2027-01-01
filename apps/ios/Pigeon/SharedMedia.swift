import SwiftUI

/// Saved pages keep their native order. The native server visit stays alive through owned presentations.
struct SharedMedia: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    let spot: Spot
    @StateObject private var chat: Conversation
    @State private var tab = 0
    @StateObject private var saved = SearchPages()
    @StateObject private var server = SearchRemote()
    @StateObject private var opening = SharedMediaOpening()
    @State private var viewed: SharedMediaOpened?
    @State private var previewed: SharedMediaOpened?
    @State private var destination: (SearchKey, Spot)?
    private struct Load: Hashable { let key: SearchKey?; let revision: Int }

    private var key: SearchKey? { SearchKey(model, thread: spot.id, tab: tab, encrypted: spot.encrypted) }
    private var savedRows: [Row] { saved.shows(key) ? saved.rows : [] }
    private var rows: [Message] { savedRows.map { Message($0, me: key?.account ?? "") }.filter { !$0.unsent && !$0.event } }
    private var far: [Row] {
        guard let key, server.shows(key), let visit = server.visit else { return [] }
        return SharedMediaPolicy.older(server.rows.filter { SharedMediaTarget($0, key: key, visit: visit) != nil }, saved: savedRows)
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
            Group {
                if dynamicTypeSize.isAccessibilitySize { categories.pickerStyle(.menu) }
                else { categories.pickerStyle(.segmented) }
            }
            .frame(minHeight: 44).padding(.horizontal, 16).padding(.vertical, 4)
            ScrollView {
                if tab == 0 {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: dynamicTypeSize.isAccessibilitySize ? 180 : 100,
                                                          maximum: dynamicTypeSize.isAccessibilitySize ? 260 : 180), spacing: 2)], spacing: 2) {
                        ForEach(rows) { message in
                            Button { open(message, from: displayed) } label: {
                                Color.clear.aspectRatio(1, contentMode: .fit).overlay { GeometryReader { space in Tile(message: message, square: space.size.width) } }.clipped()
                            }
                            .buttonStyle(.plain).accessibilityLabel(message.kind.words + ", " + Words.when(message.at))
                            .contextMenu { Button("Show in chat") { show(message, from: displayed) } }
                            .disabled(opening.busy)
                        }
                    }
                } else {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(rows) { message in
                            entry(message, from: displayed).contextMenu { Button("Show in chat") { show(message, from: displayed) } }
                            Divider()
                        }
                    }
                    .frame(maxWidth: 760).frame(maxWidth: .infinity)
                }
                SearchSavedFooter(pages: saved, key: key).padding(.horizontal, 16).padding(.vertical, 6)
                if saved.shows(key) && SearchMedia.offersOlder(loaded: saved.loaded, failed: saved.failed, cursor: saved.cursor, encrypted: spot.encrypted) { onServer }
            }
            .overlay {
                if opening.busy {
                    VStack(spacing: 8) {
                        ProgressView("Opening…")
                        Button { opening.clear() } label: { Text("Cancel").frame(minHeight: 44) }
                    }
                    .padding(12).background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
                } else if saved.shows(key) && saved.loaded && !saved.busy && !saved.failed && rows.isEmpty && far.isEmpty && !server.busy {
                    Text(tab == 0 ? "No photos or videos" : tab == 1 ? "No files" : "No links").foregroundStyle(.secondary).allowsHitTesting(false)
                }
            }
        }
        .disabled(model.accountBusy || model.hidden)
        .navigationTitle("Media, files & links").navigationBarTitleDisplayMode(.inline)
        .environmentObject(chat)
        .fullScreenCover(item: $viewed, onDismiss: returnToChat) { shown in
            Viewer(start: Message(shown.row, me: shown.target.key.account), chat: chat, among: gallery(shown.target.key),
                   reply: { select($0, from: shown.target.key, reply: true) },
                   showInChat: { select($0, from: shown.target.key, reply: false) },
                   allowsChatAction: { target($0, from: shown.target.key)?.saved == true },
                   allowsMedia: { target($0, from: shown.target.key) != nil },
                   validateMedia: { await validate($0, from: shown.target.key) })
                .task(id: model.revision) { await refresh(shown.target.key, older: false) }
        }
        .sheet(item: $previewed, onDismiss: returnToChat) { shown in
            SharedMediaPreview(opened: shown, current: { access(shown.target.key).current(shown.target) },
                               validate: { (try? await access(shown.target.key).resolve(shown.target)) != nil })
                .task(id: model.revision) { await refresh(shown.target.key, older: false) }
        }
        .task { await chat.read(model, seen: false) }
        .task(id: Load(key: displayed, revision: model.revision)) {
            guard let displayed else { clear(); return }
            await refresh(displayed, older: true)
        }
        .onChange(of: key) { _ in
            viewed = nil; previewed = nil; destination = nil
            opening.clear()
            if saved.key != key { saved.clear(); server.clear() }
        }
        .onDisappear {
            // A cover also disappears the list. Closing here would release unsaved native tokens.
            if viewed == nil && previewed == nil || key == nil || model.path.last != .media(spot) { clear() }
        }
    }

    private var categories: some View {
        Picker("Show", selection: $tab) { Text("Media").tag(0); Text("Files").tag(1); Text("Links").tag(2) }
    }

    private func clear() { saved.clear(); server.clear(); opening.clear() }

    private func current(_ scope: SearchKey) -> Bool { key == scope && model.path.last == .media(spot) }

    private func access(_ scope: SearchKey) -> SharedMediaAccess {
        SharedMediaAccess(bridge: searchBridge(scope, model) { current(scope) }, contains: { target in
            guard current(scope), target.key == scope else { return false }
            if let visit = target.visit {
                return server.shows(scope) && server.visit == visit && server.rows.contains(where: target.matches)
            }
            return saved.shows(scope) && saved.rows.contains(where: target.matches)
        })
    }

    private func target(_ message: Message, from scope: SearchKey) -> SharedMediaTarget? {
        guard current(scope), message.thread == scope.thread, !message.unsent, !message.event else { return nil }
        if saved.shows(scope), let row = saved.rows.first(where: { $0.text("id") == message.id }),
           let target = SharedMediaTarget(row, key: scope), target.kind == message.kind.rawValue { return target }
        guard server.shows(scope), let visit = server.visit,
              let row = server.rows.first(where: { $0.text("id") == message.id }),
              let target = SharedMediaTarget(row, key: scope, visit: visit), target.kind == message.kind.rawValue else { return nil }
        return target
    }

    private func validate(_ message: Message, from scope: SearchKey) async -> Message? {
        guard let target = target(message, from: scope),
              let row = try? await access(scope).resolve(target), access(scope).current(target) else { return nil }
        // Tokens can move from held to saved, or change when the same message gets a later visit.
        media.forgetFacts(message)
        return Message(row, me: scope.account)
    }

    private func gallery(_ scope: SearchKey) -> [Message] {
        guard current(scope), scope.tab == 0 else { return [] }
        let local = saved.shows(scope) ? saved.rows : []
        let remote = server.shows(scope) ? server.rows : []
        return SharedMediaPolicy.merge(saved: local, server: remote).compactMap { row in
            let message = Message(row, me: scope.account)
            return target(message, from: scope) == nil ? nil : message
        }
    }

    private func refresh(_ scope: SearchKey, older: Bool) async {
        guard current(scope) else { return }
        if !saved.shows(scope) { server.clear(); opening.clear() }
        let bridge = searchBridge(scope, model) { current(scope) }
        await saved.refresh(scope, bridge)
        guard !Task.isCancelled, bridge.current() else { return }
        if server.shows(scope) { await server.refresh()?.value }
        else if older, model.online,
                SearchMedia.startsAutomatically(loaded: saved.loaded, failed: saved.failed, cursor: saved.cursor, encrypted: spot.encrypted, count: saved.rows.count) {
            server.start(scope, bridge)
        }
        if let target = opening.target, !access(scope).current(target) { opening.clear() }
    }

    /// The full-screen viewer closes before navigation. Unsaved entries have no chat reply anchor.
    private func select(_ message: Message, from source: SearchKey?, reply: Bool) {
        guard let source, let target = target(message, from: source), target.saved, !reply || chat.canReply else { return }
        destination = (source, spot.showing(message.id, reply: reply))
    }

    private func show(_ message: Message, from source: SearchKey?) {
        // Link messages can carry a media kind; their context action still opens their exact saved anchor.
        if let source, source.tab == 2, current(source), rows.contains(where: { $0.id == message.id }) {
            destination = (source, spot.showing(message.id))
        } else { select(message, from: source, reply: false) }
        returnToChat()
    }

    private func returnToChat() {
        defer { destination = nil }
        guard let (source, target) = destination, current(source), let id = target.jump,
              let message = (rows + far.map { Message($0, me: source.account) }).first(where: { $0.id == id }),
              source.tab == 2 || self.target(message, from: source)?.saved == true,
              !target.replyOnOpen || chat.canReply else { return }
        model.leaveChat()
        model.path.append(.chat(target))
    }

    private func open(_ message: Message, from displayed: SearchKey?) {
        guard let displayed, let target = target(message, from: displayed) else { return }
        open(target)
    }

    private func open(_ target: SharedMediaTarget) {
        let access = access(target.key), media = media
        var fetch: ((Row) async -> URL?)?
        if target.key.tab == 1 { fetch = { row in
            let message = Message(row, me: target.key.account)
            media.forgetFacts(message)
            return await media.file(message, quiet: true)
        } }
        opening.start(target, access: access, fetch: fetch, cancel: {
            if target.key.tab == 1 { media.cancel(Message(["id": target.id, "thread": target.key.thread, "kind": target.kind], me: target.key.account)) }
        }) { result in
            guard let result else { Toast.say("This item isn’t available right now."); return }
            guard access.current(target) else { return }
            if target.key.tab == 2 {
                if let url = SharedMediaPolicy.link(result.row, key: target.key), !model.follow(url) { UIApplication.shared.open(url) }
            } else if result.file != nil { previewed = result } else { viewed = result }
        }
    }

    @ViewBuilder private func entry(_ message: Message, from displayed: SearchKey?) -> some View {
        if tab == 1 {
            if message.kind == .voice || message.kind == .audio {
                VoiceBubble(message: message, ink: .primary).padding(.horizontal, 16).padding(.vertical, 6)
            } else {
                Button { open(message, from: displayed) } label: { SharedMediaFileLabel(message: message) }
                    .buttonStyle(.plain).disabled(opening.busy)
            }
        } else {
            ForEach(Self.links(message.body), id: \.self) { url in
                Button {
                    guard let displayed, current(displayed), rows.contains(where: { $0.id == message.id }) else { return }
                    if !model.follow(url) { UIApplication.shared.open(url) }
                } label: { linkLabel(url) }
                .buttonStyle(.plain)
            }
        }
    }

    static func links(_ text: String) -> [URL] {
        let finder = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue)
        return (finder?.matches(in: text, range: NSRange(text.startIndex..., in: text)) ?? []).compactMap(\.url).filter { $0.scheme == "https" || $0.scheme == "http" }
    }

    private func linkLabel(_ url: URL) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "link").frame(width: 36, height: 36).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 8))
            VStack(alignment: .leading, spacing: 2) {
                Text(url.host ?? "").foregroundStyle(Color.primary)
                Text(url.absoluteString).font(.caption).foregroundStyle(.secondary)
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 16).padding(.vertical, 6)
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
    }

    private var onServer: some View {
        let displayed = key
        return VStack(alignment: .leading, spacing: 0) {
            if !far.isEmpty {
                Text("On Messenger").font(.headline).padding(.horizontal, 16).padding(.top, 12).padding(.bottom, 4)
            }
            ForEach(far, id: \.selfID) { row in
                Button {
                    guard let displayed, current(displayed), let visit = server.visit, far.contains(where: { $0.text("id") == row.text("id") }),
                          let target = SharedMediaTarget(row, key: displayed, visit: visit) else { return }
                    open(target)
                } label: {
                    if let displayed, tab == 2, let url = SharedMediaPolicy.link(row, key: displayed) { linkLabel(url) }
                    else {
                        HStack(spacing: 10) {
                            Image(systemName: tab == 0 ? row.text("kind") == "Video" ? "video" : "photo" : "doc").frame(width: 36, height: 36).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 8))
                            VStack(alignment: .leading, spacing: 2) {
                                Text(row.words("name") ?? (tab == 2 ? "Link" : (Kind(rawValue: row.text("kind")) ?? .other).words)).foregroundStyle(Color.primary)
                                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
                                if row.number("at") > 0 { Text(Words.when(row.date("at"))).font(.caption).foregroundStyle(.secondary) }
                            }
                            .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(.horizontal, 16).padding(.vertical, 6)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
                    }
                }
                .buttonStyle(.plain).disabled(opening.busy || tab != 2 && !row.flag("saved") && !model.online)
                .contextMenu {
                    if row.flag("saved") { Button("Show in chat") { show(Message(row, me: displayed?.account ?? ""), from: displayed) } }
                }
            }
            if server.shows(key) && server.busy { ProgressView().frame(maxWidth: .infinity, minHeight: 44).padding(.vertical, 4) }
            else if server.shows(key) && server.phase == .failed {
                Button { server.retry() } label: {
                    Text("Couldn’t load older results. Try again.")
                        .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, minHeight: 44)
                }
                .disabled(!canAsk).padding(.horizontal, 16).padding(.vertical, 4)
            } else if server.shows(key) && server.phase == .unsupported {
                Text("Older media isn’t available for this chat.").foregroundStyle(.secondary)
                    .padding(.horizontal, 16).padding(.vertical, 8)
            } else if !server.shows(key) || !server.asked || server.more {
                Button { ask() } label: { Text("Look for older ones").frame(maxWidth: .infinity, minHeight: 44) }
                    .disabled(!canAsk).padding(.horizontal, 16).padding(.vertical, 4)
            }
        }
        .frame(maxWidth: 760).frame(maxWidth: .infinity)
    }

    private func ask() {
        guard canAsk, let key else { return }
        if server.shows(key) && server.asked { server.next() }
        else { server.start(key, searchBridge(key, model) { current(key) }) }
    }
}

private extension Dictionary where Key == String, Value == Any { var selfID: String { text("id") } }

private struct SharedMediaFileLabel: View {
    @EnvironmentObject private var media: Media
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let message: Message
    @State private var facts: Media.Facts?

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "doc.fill").frame(width: 36, height: 36).background(Color(.secondarySystemFill), in: Circle())
            VStack(alignment: .leading, spacing: 2) {
                Text(facts.map { $0.name.isEmpty ? message.kind.words : $0.name } ?? message.kind.words).font(.subheadline.bold())
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
                if let size = facts?.size, size > 0 { Text(Words.size(size)).font(.caption) }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(Color.primary).padding(.horizontal, 16).padding(.vertical, 6)
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
        .task(id: media.version) { facts = await media.facts(message) }
    }
}
