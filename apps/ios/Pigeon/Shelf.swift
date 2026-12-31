import SwiftUI

/// The account's stickers, sticker search and GIFs, to be sent with a tap.
struct Shelf: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    let spot: Spot, encrypted: Bool
    let reply: AttachmentReply?
    let sent: (AttachmentReply?) -> Void
    @State var gifs: Bool
    @State private var query = ""
    @State private var items: [Item] = []
    @State private var packs: [Item] = []
    @State private var pack: Item?
    @State private var more = false
    @State private var busy = true
    @State private var failed = false
    @State private var recents: [(thread: String, id: String)] = []

    struct Item: Identifiable, Hashable { let id: Int; let name: String }

    var body: some View {
        NavigationStack {
            VStack(spacing: 8) {
                Picker("", selection: $gifs) { Text("Stickers").tag(false); Text("GIFs").tag(true) }.pickerStyle(.segmented).padding(.horizontal)
                HStack {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField(gifs ? "Search GIFs" : "Search stickers", text: $query).submitLabel(.search).autocorrectionDisabled()
                    if !query.isEmpty { Button { query = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }.accessibilityLabel("Clear") }
                }
                .padding(9).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 10)).padding(.horizontal)
                if !gifs && query.isEmpty && !packs.isEmpty { packRow }
                ScrollView {
                    if !gifs && query.isEmpty && pack == nil && !recents.isEmpty { recentGrid }
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: gifs ? 110 : 72), spacing: 8)], spacing: 8) {
                        ForEach(items) { item in
                            Button { send(item) } label: { Preview(item: item, gif: gifs) }.buttonStyle(.plain).accessibilityLabel(item.name.isEmpty ? (gifs ? "GIF" : "Sticker") : item.name)
                        }
                    }
                    .padding(.horizontal)
                    if more && !busy { Button("More") { Task { await load(next: true) } }.padding() }
                }
                .overlay {
                    if busy { ProgressView() } else if failed { Button("Couldn’t load. Try again.") { Task { await load(next: false) } } }
                    else if items.isEmpty && (gifs || !query.isEmpty || pack != nil || recents.isEmpty) { Text(gifs ? "No GIFs found" : "No stickers found").foregroundStyle(.secondary) }
                }
            }
            .navigationTitle(gifs ? "GIFs" : pack?.name ?? "Stickers").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .task(id: "\(gifs) \(query) \(pack?.id ?? 0)") {
            if !query.isEmpty { try? await Task.sleep(nanoseconds: 400_000_000) }
            if !Task.isCancelled { await load(next: false) }
        }
    }

    private var packRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack {
                Button("Recent") { pack = nil }.tint(pack == nil ? Color.pigeon : .secondary)
                ForEach(packs) { one in Button(one.name.isEmpty ? "Sticker pack" : one.name) { pack = one }.tint(pack == one ? Color.pigeon : .secondary) }
            }
            .buttonStyle(.bordered).buttonBorderShape(.capsule).font(.footnote).padding(.horizontal)
        }
    }

    private var recentGrid: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 72), spacing: 8)], spacing: 8) {
            ForEach(recents, id: \.id) { one in
                Button { post(Outbox.Item(thread: spot.id, copied: [one.thread, one.id]), replyingTo: reply) } label: {
                    StickerView(message: Message(["id": one.id, "thread": one.thread, "kind": "Sticker"], me: "")).scaleEffect(0.55).frame(width: 72, height: 72)
                }
                .buttonStyle(.plain).accessibilityLabel("Sticker")
            }
        }
        .padding(.horizontal)
    }

    private func load(next: Bool) async {
        busy = true
        failed = false
        if !next { items = []; more = false }
        defer { busy = false }
        if gifs {
            guard let found = await lines("gif_search", ["query": query]) else { failed = true; return }
            items = found.compactMap(Self.item)
            return
        }
        if query.isEmpty && packs.isEmpty {
            recents = ((try? await model.ask("sticker_recents", ["catalog_only": false]))?.rows("rows") ?? []).prefix(24).map { (thread: $0.text("thread"), id: $0.text("id")) }
            let found = await lines("sticker_tray", ["more": false]) ?? []
            packs = found.dropFirst().compactMap(Self.item)
        }
        if !query.isEmpty {
            guard let found = await lines("sticker_search", ["query": query]) else { failed = true; return }
            items = found.compactMap(Self.item)
        } else if let pack {
            guard let found = await lines("sticker_pack", ["pack": pack.id, "more": next]) else { failed = true; return }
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
        guard !busy else { return }
        let reply = reply
        if !gifs { post(Outbox.Item(thread: spot.id, sticker: item.id), replyingTo: reply); return }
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

    private func post(_ item: Outbox.Item, replyingTo reply: AttachmentReply?) {
        outbox.send(item.answering(reply))
        sent(reply)
        dismiss()
    }

    private struct Preview: View {
        @EnvironmentObject private var model: Model
        let item: Item, gif: Bool
        @State private var image: UIImage?

        var body: some View {
            ZStack { if let image { Moving(image: image) } else { RoundedRectangle(cornerRadius: 8).fill(Color(.tertiarySystemFill)) } }
                .frame(height: gif ? 90 : 72).frame(maxWidth: .infinity).clipShape(RoundedRectangle(cornerRadius: 8)).contentShape(Rectangle())
                .task(id: item) {
                    guard image == nil else { return }
                    let to = FileManager.default.temporaryDirectory.appendingPathComponent((gif ? "gif-" : "sticker-") + "\(item.id)")
                    if gif || !FileManager.default.fileExists(atPath: to.path) {
                        guard (try? await model.ask(gif ? "gif_preview" : "sticker_picture", [gif ? "gif" : "sticker": item.id, "to": to.path], slow: true)) != nil else { return }
                    }
                    image = await Pictures.moving(to, edge: 240)
                    if image == nil { image = await Pictures.load(to, edge: 240) }
                }
        }
    }
}
