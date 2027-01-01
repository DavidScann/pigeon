import SwiftUI

/// The account's stickers, sticker search and GIFs, to be sent with a tap.
struct Shelf: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var keep: Keep
    @Environment(\.dismiss) private var dismiss
    let spot: Spot, encrypted: Bool
    let reply: AttachmentReply?
    let sent: (AttachmentReply?) -> Void
    @State private var gifs = false
    @State private var query = ""
    @State private var items: [Item] = []
    @State private var packs: [Item] = []
    @State private var pack: Item?
    @State private var favoritesOnly = false
    @State private var morePacks = false
    @State private var loadingPacks = false
    @State private var loadedTray = false
    @State private var turn = UUID()
    private var favorites: [[String]] { keep.saved.stickerFavorites ?? [] }
    @State private var history = StickerHistory()
    private var displayed: [StickerHistory.Entry] {
        favoritesOnly ? history.favorites(favorites) : history.recent
    }

    private func toggle(_ pair: [String]) {
        keep.change { saved in
            saved.stickerFavorites = StickerHistory.toggling(pair, in: saved.stickerFavorites ?? [])
        }
    }
    @State private var more = false
    @State private var busy = true
    @State private var failed = false
    @State private var stickerSending: Task<Void, Never>?

    struct Item: Identifiable, Hashable { let id: Int; let name: String }

    var body: some View {
        NavigationStack {
            VStack(spacing: 6) {
                Group {
                    if dynamicTypeSize.isAccessibilitySize { categories.pickerStyle(.menu) }
                    else { categories.pickerStyle(.segmented) }
                }
                .frame(minHeight: 44).padding(.horizontal, 16)
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField(gifs ? "Search GIFs" : "Search stickers", text: $query).submitLabel(.search).autocorrectionDisabled().frame(minHeight: 44)
                    if !query.isEmpty {
                        Button { query = "" } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary).frame(minWidth: 44, minHeight: 44)
                        }.accessibilityLabel("Clear")
                    }
                }
                .padding(.leading, 10).padding(.trailing, query.isEmpty ? 10 : 0)
                .background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 10)).padding(.horizontal, 16)
                if !gifs && query.isEmpty { packRow }
                ScrollView {
                    if !gifs && query.isEmpty && pack == nil && !displayed.isEmpty { recentGrid }
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: gifs ? 110 : 72), spacing: 8)], spacing: 8) {
                        ForEach(items) { item in
                            Button { send(item) } label: { Preview(item: item, gif: gifs) }.buttonStyle(.plain).accessibilityLabel(item.name.isEmpty ? (gifs ? "GIF" : "Sticker") : item.name)
                        }
                    }
                    .padding(.horizontal)
                    if more && !busy {
                        Button { Task { await load(next: true) } } label: { Text("More").frame(minHeight: 44) }
                            .padding(.vertical, 4)
                    }
                }
                .overlay {
                    if busy { ProgressView() } else if failed {
                        Button { Task { await load(next: false) } } label: {
                            Text("Couldn’t load. Try again.").multilineTextAlignment(.center)
                                .fixedSize(horizontal: false, vertical: true).frame(minHeight: 44).padding(.horizontal, 16)
                        }
                    } else if items.isEmpty && (gifs || !query.isEmpty || pack != nil || displayed.isEmpty) {
                        Text(gifs ? "No GIFs found" : favoritesOnly && pack == nil && query.isEmpty ? "Hold a recent sticker to add it to Favorites." : "No stickers found")
                            .foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.horizontal, 16)
                    }
                }
            }
            .navigationTitle(gifs ? "GIFs" : pack?.name ?? "Stickers").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .task(id: "\(gifs) \(query) \(pack?.id ?? 0)") {
            if !query.isEmpty { try? await Task.sleep(nanoseconds: 400_000_000) }
            if !Task.isCancelled { await load(next: false) }
        }
        .onDisappear { stickerSending?.cancel() }
        .onChange(of: model.hidden) { if $0 { stickerSending?.cancel() } }
        .onChange(of: model.sendingAllowed) { if !$0 { stickerSending?.cancel() } }
        .onChange(of: model.accountGeneration) { _ in stickerSending?.cancel() }
    }

    private var categories: some View {
        Picker("Show", selection: $gifs) { Text("Stickers").tag(false); Text("GIFs").tag(true) }
    }

    private var packRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                packButton("Recent", selected: pack == nil && !favoritesOnly) { favoritesOnly = false; pack = nil }
                packButton("Favorites", selected: pack == nil && favoritesOnly) { favoritesOnly = true; pack = nil }
                ForEach(packs) { one in
                    packButton(one.name.isEmpty ? "Sticker pack" : one.name, selected: pack == one) { pack = one }
                }
                if morePacks { packButton("More packs") { Task { await loadPacks(next: true) } }.disabled(loadingPacks) }
            }
            .padding(.horizontal, 16)
        }
    }

    private func packButton(_ title: String, selected: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.footnote).padding(.horizontal, 12).frame(minHeight: 44)
                .foregroundStyle(selected ? Color.pigeon : .secondary)
                .background(selected ? Color.pigeon.opacity(0.12) : Color(.secondarySystemFill), in: Capsule())
        }
        .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var recentGrid: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 72), spacing: 8)], spacing: 8) {
            ForEach(displayed, id: \.pair) { one in
                let pair = one.pair
                Button { sendRecent(thread: one.thread, message: one.id) } label: {
                    StickerView(message: Message(["id": one.id, "thread": one.thread, "kind": "Sticker"], me: "")).scaleEffect(0.55).frame(width: 72, height: 72)
                }
                .buttonStyle(.plain).accessibilityLabel(favorites.contains(pair) ? "Favorite sticker" : "Sticker")
                .contextMenu {
                    Button(favorites.contains(pair) ? "Remove from Favorites" : "Add to Favorites") { toggle(pair) }
                }
            }
        }
        .padding(.horizontal)
    }

    private func loadPacks(next: Bool) async {
        guard !model.demo else { loadedTray = true; return }
        guard !loadingPacks else { return }
        loadingPacks = true
        defer { loadingPacks = false }
        guard let found = await lines("sticker_tray", ["more": next]), !Task.isCancelled else {
            if !Task.isCancelled { morePacks = true; Toast.say("Couldn’t load sticker packs.") }
            return
        }
        var seen = Set(next ? packs.map(\.id) : [])
        let fresh = found.dropFirst().compactMap(Self.item).filter { seen.insert($0.id).inserted }
        packs = next ? packs + fresh : fresh
        morePacks = found.first == "1"
        loadedTray = true
    }

    private func load(next: Bool) async {
        let mine = UUID()
        turn = mine
        busy = true
        failed = false
        if !next { items = []; more = false }
        defer { if turn == mine { busy = false } }
        if gifs {
            guard let found = await lines("gif_search", ["query": query]) else { failed = true; return }
            guard turn == mine, !Task.isCancelled else { return }
            items = found.compactMap(Self.item)
            return
        }
        if query.isEmpty && !loadedTray {
            let saved = (try? await model.ask("sticker_recents", ["catalog_only": !encrypted, "favorites": favorites]))?.rows("rows") ?? []
            guard turn == mine, !Task.isCancelled else { return }
            history = StickerHistory(saved)
            await loadPacks(next: false)
            guard turn == mine, !Task.isCancelled else { return }
        }
        if !query.isEmpty {
            guard let found = await lines("sticker_search", ["query": query]) else { failed = true; return }
            guard turn == mine, !Task.isCancelled else { return }
            items = found.compactMap(Self.item)
        } else if let pack {
            guard let found = await lines("sticker_pack", ["pack": pack.id, "more": next]) else { failed = true; return }
            guard turn == mine, !Task.isCancelled else { return }
            more = found.first == "1"
            let fresh = found.dropFirst().compactMap(Self.item)
            items = next ? items + fresh.filter { !items.contains($0) } : fresh
        }
    }

    private func lines(_ what: String, _ fields: [String: Any?]) async -> [String]? {
        let found = (try? await model.ask(what, fields, slow: true))?["lines"] as? [String]
        return Task.isCancelled ? [] : found
    }

    private static func item(_ line: String) -> Item? {
        let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false)
        return parts.first.flatMap { Int($0) }.map { Item(id: $0, name: parts.count > 1 ? String(parts[1]) : "") }
    }

    private func send(_ item: Item) {
        guard !busy, stickerSending == nil, model.requireSending() else { return }
        let reply = reply
        if !gifs {
            if encrypted { sendSticker(.catalog(item.id), replyingTo: reply) }
            else { post(Outbox.Item(thread: spot.id, sticker: item.id), replyingTo: reply) }
            return
        }
        busy = true
        Task {
            defer { busy = false }
            guard let to = outbox.place(encrypted ? "mp4" : "gif"),
                  (try? await model.ask("gif_file", ["gif": item.id, "video": encrypted, "to": to.path], slow: true)) != nil else { Toast.say("Couldn’t load this GIF."); return }
            var file: OutFile
            switch (encrypted, FileType.ending(to)) {
            case (true, "mp4"):
                let still = await Maker.frame(to)
                file = OutFile(path: to.path, name: "Animation.mp4", mime: "video/mp4", width: still?.cgImage?.width ?? 0, height: still?.cgImage?.height ?? 0,
                               thumbnail: still.flatMap { Maker.thumbnail($0, beside: to) }, gif: true)
            case (true, _):
                guard let video = outbox.place("mp4"), let made = try? await Maker.gif(to, to: video) else { Toast.say("This GIF can’t be converted."); return }
                file = made
            case (false, let ending): file = OutFile(path: to.path, name: "Animation." + (ending ?? "gif"), mime: ending == "webp" ? "image/webp" : ending == "mp4" ? "video/mp4" : "image/gif")
            }
            post(Outbox.Item(thread: spot.id, file: file), replyingTo: reply)
        }
    }

    private func sendRecent(thread: String, message: String) {
        guard !busy, stickerSending == nil, model.requireSending() else { return }
        let reply = reply
        if encrypted { sendSticker(.recent(thread: thread, message: message), replyingTo: reply) }
        else { post(Outbox.Item(thread: spot.id, copied: [thread, message]), replyingTo: reply) }
    }

    private func sendSticker(_ source: StickerSend.Source, replyingTo reply: AttachmentReply?) {
        guard let driver = StickerSendBridge.driver(model: model, outbox: outbox, thread: spot.id) else { return }
        busy = true
        stickerSending = Task {
            defer { busy = false; stickerSending = nil }
            do {
                let prepared = try await StickerSend.prepare(source, using: driver)
                // post owns the selected WebP on acceptance and discards it on refusal.
                defer { prepared.discard(keepingFile: true) }
                guard !Task.isCancelled, prepared.current() else { prepared.discard(); return }
                post(Outbox.Item(thread: spot.id, file: prepared.file), replyingTo: reply)
            } catch is CancellationError {
                // Closing the picker, locking or switching accounts abandons this pick.
            } catch {
                if !Task.isCancelled, driver.current() { Toast.say((error as? StickerSend.Trouble)?.words ?? "Couldn’t load this sticker.") }
            }
        }
    }

    private func post(_ item: Outbox.Item, replyingTo reply: AttachmentReply?) {
        guard outbox.send(item.answering(reply)) else {
            if let file = item.file { PhotoBatch.Selection(files: [file], text: "").discard() }
            return
        }
        sent(reply)
        dismiss()
    }

    private struct Preview: View {
        @EnvironmentObject private var model: Model
        let item: Item, gif: Bool
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        @State private var image: UIImage?

        var body: some View {
            ZStack { if let image { Moving(image: image) } else { RoundedRectangle(cornerRadius: 8).fill(Color(.tertiarySystemFill)) } }
                .frame(height: gif ? 90 : 72).frame(maxWidth: .infinity).clipShape(RoundedRectangle(cornerRadius: 8)).contentShape(Rectangle())
                .task(id: "\(gif)-\(item.id)-\(reduceMotion)-\(model.sparing)") {
                    image = nil
                    let generation = model.accountGeneration
                    let to = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
                    defer { try? FileManager.default.removeItem(at: to) }
                    let animate = !reduceMotion && !model.sparing
                    for moving in (!gif && animate ? [true, false] : [false]) {
                        guard !Task.isCancelled, model.isCurrentAccount(generation) else { return }
                        let fields: Row = gif ? ["gif": item.id, "to": to.path] : ["sticker": item.id, "moving": moving, "to": to.path]
                        guard (try? await model.ask(gif ? "gif_preview" : "sticker_picture", fields, slow: true)) != nil else { continue }
                        var preview = animate ? await Pictures.moving(to, edge: gif ? 180 : 112) : nil
                        if preview == nil { preview = await Pictures.load(to, edge: 240) }
                        guard !Task.isCancelled, model.isCurrentAccount(generation) else { return }
                        if let preview { image = preview; return }
                    }
                }
        }
    }
}
