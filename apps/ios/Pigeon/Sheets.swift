import AVKit
import Photos
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

enum MessageAct: String, CaseIterable {
    case reply, copy, forward, edit, unsend, share, save, link, pin, unpin, bump, remind, earlier, remove, reactions, anyReaction
}

/// What can be done with a held message: reactions over it, the rest under it.
struct MessageActions: View {
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var model: Model
    let message: Message
    @ObservedObject var chat: Conversation
    let look: Look
    let close: () -> Void
    let act: (MessageAct, Message) -> Void
    @State private var here = false

    private var sendable: Bool { chat.kind == 1 || chat.kind == 2 }

    private var rows: [(act: MessageAct, name: String, icon: String)] {
        var out: [(MessageAct, String, String)] = []
        let text = !message.body.isEmpty
        if sendable { out.append((.reply, "Reply", "arrowshape.turn.up.left")) }
        if text || message.kind.filed { out.append((.copy, "Copy", "doc.on.doc")) }
        if text || message.kind.filed { out.append((.forward, "Forward", "arrowshape.turn.up.right")) }
        if message.own && sendable && message.kind == .text && text { out.append((.edit, "Edit", "pencil")) }
        if message.own && sendable { out.append((.unsend, "Unsend", "arrow.uturn.backward")) }
        if [.image, .camera, .video, .gif].contains(message.kind) { out.append((.save, "Save", "square.and.arrow.down")) }
        if text || message.kind.filed || message.card != nil { out.append((.share, "Share", "square.and.arrow.up")) }
        if let url = message.card?.url, !url.isEmpty { out.append((.link, "Copy link", "link")) }
        if sendable && (chat.info?.removal == 1 || message.id.allSatisfy(\.isNumber)) {
            out.append(message.pinned ? (.unpin, "Unpin", "pin.slash") : (.pin, "Pin", "pin"))
        }
        if chat.kind == 2 && message.kind != .bumped && !message.kind.once { out.append((.bump, "Bump", "arrow.up.message")) }
        out.append((.remind, "Remind me", "bell"))
        if message.earlier > 0 { out.append((.earlier, "See edits", "clock.arrow.circlepath")) }
        if chat.info?.removal == 1 { out.append((.remove, "Remove for you", "trash")) }
        if chat.info?.removal == 2 { out.append((.remove, "Remove from this device", "trash")) }
        return out.map { (act: $0.0, name: $0.1, icon: $0.2) }
    }

    var body: some View {
        ZStack {
            Rectangle().fill(.ultraThinMaterial).ignoresSafeArea().onTapGesture(perform: close).accessibilityLabel("Close").accessibilityAddTraits(.isButton)
            ScrollView {
                VStack(alignment: message.own ? .trailing : .leading, spacing: 10) {
                    if sendable { reactions }
                    MessageBody(line: Line(id: message.id, message: message), look: look, tap: { _ in })
                        .allowsHitTesting(false).frame(maxWidth: 300, maxHeight: 260, alignment: message.own ? .bottomTrailing : .topLeading).clipped()
                    VStack(spacing: 0) {
                        ForEach(rows, id: \.act) { row in
                            Button(role: row.act == .remove || row.act == .unsend ? .destructive : nil) { act(row.act, message) } label: {
                                HStack { Text(row.name); Spacer(); Image(systemName: row.icon) }.padding(.horizontal, 16).padding(.vertical, 11).contentShape(Rectangle())
                            }
                            if row.act != rows.last?.act { Divider() }
                        }
                    }
                    .frame(width: 250).background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .tint(.primary)
                }
                .frame(maxWidth: .infinity, alignment: message.own ? .trailing : .leading).padding(16)
                .scaleEffect(here ? 1 : 0.92).opacity(here ? 1 : 0)
            }
            .frame(maxHeight: .infinity).scrollIndicators(.hidden)
            .background(Color.clear.contentShape(Rectangle()).onTapGesture(perform: close))
        }
        .onAppear { withAnimation(.spring(response: 0.25, dampingFraction: 0.85)) { here = true } }
        .accessibilityAddTraits(.isModal)
    }

    private var reactions: some View {
        let mine = outbox.mine(message)
        let choices = Emoji.quick + (mine.isEmpty || Emoji.quick.contains { Emoji.same($0, mine) } ? [] : [mine])
        return HStack(spacing: 4) {
            ForEach(choices, id: \.self) { emoji in
                Button { close(); outbox.react(emoji, to: message) } label: {
                    Text(emoji).font(.system(size: 28)).frame(width: 40, height: 44)
                        .background(Emoji.same(emoji, mine) ? look.accent.opacity(0.25) : .clear, in: RoundedRectangle(cornerRadius: 12))
                }
                .accessibilityLabel(emoji + (Emoji.same(emoji, mine) ? ", selected" : ""))
            }
            Button { act(.anyReaction, message) } label: { Image(systemName: "plus").font(.headline).frame(width: 36, height: 36).background(Color(.tertiarySystemFill), in: Circle()) }
                .accessibilityLabel("More reactions")
        }
        .buttonStyle(.plain).padding(.horizontal, 8).padding(.vertical, 4).background(Color(.secondarySystemGroupedBackground), in: Capsule())
        .shadow(color: .black.opacity(0.12), radius: 8, y: 2)
    }
}

// MARK: Sheets of a chat

enum ChatSheet: Identifiable {
    case files, stickers(gifs: Bool), poll, contact, theme, forward(Message), emoji(Message), reactions(Message), earlier(Message), once(Message), remind(Message)

    var id: String {
        switch self {
        case .files: return "files"
        case .stickers(let gifs): return gifs ? "gifs" : "stickers"
        case .poll: return "poll"
        case .contact: return "contact"
        case .theme: return "theme"
        case .forward(let message): return "forward" + message.id
        case .emoji(let message): return "emoji" + message.id
        case .reactions(let message): return "reactions" + message.id
        case .earlier(let message): return "earlier" + message.id
        case .once(let message): return "once" + message.id
        case .remind(let message): return "remind" + message.id
        }
    }
}

struct ChatSheets: View {
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var keep: Keep
    let sheet: ChatSheet, spot: Spot
    @ObservedObject var chat: Conversation
    @ObservedObject var draft: Draft

    var body: some View {
        switch sheet {
        case .files: SendFiles(files: draft.picked, spot: spot, encrypted: chat.kind == 2,
                              reply: draft.attachmentReply(in: spot.id), sent: sentAttachment) { draft.picked = [] }
        case .stickers(let gifs): Shelf(spot: spot, encrypted: chat.kind == 2, reply: draft.attachmentReply(in: spot.id),
                                        sent: sentAttachment, gifs: gifs).presentationDetents([.medium, .large])
        case .poll: NewPoll(spot: spot)
        case .contact: ShareContact(spot: spot)
        case .theme: ThemePicker(spot: spot, everyone: chat.info?.theme == true, current: chat.theme)
        case .forward(let message): Forward(message: message, files: [])
        case .emoji(let message): EmojiSheet { outbox.react($0, to: message) }.presentationDetents([.height(140)])
        case .reactions(let message): ReactionPeople(message: message)
        case .earlier(let message): EarlierTexts(message: message).presentationDetents([.medium, .large])
        case .once(let message): OnceView(message: message)
        case .remind(let message): RemindView(message: message, name: chat.info?.title ?? spot.name).presentationDetents([.medium, .large])
        }
    }

    private func sentAttachment(_ reply: AttachmentReply?) {
        draft.sentAttachment(reply)
        draft.save(keep, spot.id)
    }
}

/// When to be reminded of a message.
struct RemindView: View {
    @Environment(\.dismiss) private var dismiss
    let message: Message, name: String
    @State private var date = Date().addingTimeInterval(3600)

    /// The next time the clock shows this hour.
    private func next(_ hour: Int) -> Date { Calendar.current.nextDate(after: Date(), matching: DateComponents(hour: hour, minute: 0), matchingPolicy: .nextTime) ?? Date().addingTimeInterval(3600) }

    var body: some View {
        NavigationStack {
            Form {
                Button("+ 1 hour") { set(Date().addingTimeInterval(3600)) }
                ForEach([next(9), next(18)].sorted(), id: \.self) { at in Button((Calendar.current.isDateInToday(at) ? "Today, " : "Tomorrow, ") + at.formatted(date: .omitted, time: .shortened)) { set(at) } }
                Section {
                    DatePicker("Select date", selection: $date, in: Date()...)
                    Button("Set reminder") { set(date) }
                }
            }
            .navigationTitle("Set a reminder").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
    }

    private func set(_ at: Date) {
        guard at > Date() else { Toast.say("Please select a time in the future"); return }
        dismiss()
        Task { await Notices.remind(message, in: name, at: at) }
    }
}

/// Any emoji, from the system's keyboard.
struct EmojiSheet: View {
    @Environment(\.dismiss) private var dismiss
    var title = "React"
    let choose: (String) -> Void

    var body: some View {
        VStack(spacing: 12) {
            Text(title).font(.headline)
            Field { choose($0); dismiss() }.frame(width: 80, height: 50).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 12))
        }
        .padding()
    }

    private struct Field: UIViewRepresentable {
        let choose: (String) -> Void

        final class EmojiField: UITextField {
            override var textInputContextIdentifier: String? { "" }
            override var textInputMode: UITextInputMode? { UITextInputMode.activeInputModes.first { $0.primaryLanguage == "emoji" } ?? super.textInputMode }
        }

        final class Minder: NSObject, UITextFieldDelegate {
            let choose: (String) -> Void
            init(_ choose: @escaping (String) -> Void) { self.choose = choose }
            func textField(_ field: UITextField, shouldChangeCharactersIn range: NSRange, replacementString text: String) -> Bool {
                if let first = text.first, first.isEmoji { choose(String(first)) }
                return false
            }
        }

        func makeCoordinator() -> Minder { Minder(choose) }

        func makeUIView(context: Context) -> EmojiField {
            let field = EmojiField()
            field.delegate = context.coordinator
            field.textAlignment = .center
            field.font = .systemFont(ofSize: 30)
            field.accessibilityLabel = "Emoji"
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { field.becomeFirstResponder() }
            return field
        }

        func updateUIView(_ field: EmojiField, context: Context) {}
    }
}

struct ReactionPeople: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    let message: Message
    @State private var people: [(id: String, name: String, emoji: String)]?
    @State private var only: String?

    var body: some View {
        NavigationStack {
            List {
                let all = people ?? []
                let kinds = Dictionary(grouping: all, by: \.emoji).map { (emoji: $0.key, count: $0.value.count) }.sorted { ($0.count, $0.emoji) > ($1.count, $1.emoji) }
                if kinds.count > 1 {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            chip("All \(all.count)", nil)
                            ForEach(kinds, id: \.emoji) { chip("\($0.emoji) \($0.count)", $0.emoji) }
                        }
                    }
                    .listRowSeparator(.hidden)
                }
                ForEach(all.filter { only == nil || $0.emoji == only }, id: \.id) { one in
                    let own = one.id == model.account
                    Button { if own { outbox.react(one.emoji, to: message); dismiss() } } label: {
                        HStack {
                            Face(person: one.id, name: one.name, size: 40)
                            VStack(alignment: .leading) { Text(own ? "You" : one.name); if own { Text("Tap to remove").font(.caption).foregroundStyle(.secondary) } }
                            Spacer()
                            Text(one.emoji).font(.title2)
                        }
                    }
                    .buttonStyle(.plain).disabled(!own)
                }
            }
            .listStyle(.plain)
            .overlay { if people == nil { ProgressView() } else if people!.isEmpty { Text("No reactions to show").foregroundStyle(.secondary) } }
            .navigationTitle("Reactions").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .task {
            var found: [(id: String, name: String, emoji: String)] = [], after: String?
            for _ in 0..<20 {
                guard let page = (try? await model.ask("reaction_people", ["message": message.id, "after": after], in: message.thread))?.rows("people"), !page.isEmpty else { break }
                found += page.map { (id: $0.text("id"), name: $0.words("name") ?? "Messenger user", emoji: $0.text("emoji")) }
                guard let last = found.last?.id, last != after else { break }
                after = last
            }
            var seen = Set<String>()
            people = found.filter { seen.insert($0.id).inserted }
        }
    }

    private func chip(_ text: String, _ emoji: String?) -> some View {
        Button(text) { only = emoji }.font(.subheadline.bold()).buttonStyle(.bordered).tint(only == emoji ? Color.pigeon : .secondary)
    }
}

struct EarlierTexts: View {
    @EnvironmentObject private var model: Model
    let message: Message
    @State private var texts: [Row] = []

    var body: some View {
        NavigationStack {
            List(Array(texts.enumerated()), id: \.offset) { _, row in
                VStack(alignment: .leading, spacing: 4) {
                    Text(row.text("text")).textSelection(.enabled)
                    Text("Until " + Words.divider(row.date("replaced_ms"))).font(.caption).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Edit history").navigationBarTitleDisplayMode(.inline)
        }
        .task { texts = (try? await model.ask("earlier", ["message": message.id], in: message.thread))?.rows("texts") ?? [] }
    }
}

struct NewPoll: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    let spot: Spot
    @State private var question = ""
    @State private var options = ["", ""]
    @State private var busy = false

    private var ready: [String] { options.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty } }

    var body: some View {
        NavigationStack {
            Form {
                Section { TextField("Ask a question", text: $question) }
                Section("Options") {
                    ForEach(options.indices, id: \.self) { TextField("Option \($0 + 1)", text: $options[$0]) }
                    if options.count < 100 { Button("Add option") { options.append("") } }
                }
            }
            .navigationTitle("Create poll").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        busy = true
                        Task {
                            if await Polls.send(model, "new_poll", ["question": question.trimmingCharacters(in: .whitespacesAndNewlines), "options": ready], in: spot.id, done: "Poll created.") { dismiss() }
                            busy = false
                        }
                    }
                    .disabled(busy || ready.count < 2 || question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}

/// A photo or video that may be seen once. It is held in memory only.
struct OnceView: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    let message: Message
    @State private var image: UIImage?
    @State private var player: AVPlayer?
    @State private var loader: Remembered?
    @State private var failed = false

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let image { Image(uiImage: image).resizable().scaledToFit() }
            else if let player { VideoPlayer(player: player).onAppear { player.play() } }
            else if failed { Text("This can’t be opened right now.").foregroundStyle(.white) }
            else { ProgressView().tint(.white) }
        }
        .overlay(alignment: .topTrailing) { Button { dismiss() } label: { Image(systemName: "xmark").font(.headline).padding(12).background(.ultraThinMaterial, in: Circle()) }.padding().accessibilityLabel("Close") }
        .interactiveDismissDisabled(image == nil && player == nil && !failed)
        .onChange(of: scene) { if $0 != .active { dismiss() } }
        .onDisappear { player?.pause(); Task { await model.reload() } }
        .task {
            guard let text = (try? await model.ask("view_once", ["message": message.id], in: message.thread, slow: true))?.words("bytes"), let data = Data(base64Encoded: text) else { failed = true; return }
            if message.kind == .oncePhoto || message.kind == .replayPhoto {
                guard let found = await Pictures.load(data, edge: 2400) else { failed = true; return }
                guard await opened() else { return }
                image = found
            } else {
                guard await opened() else { return }
                let held = Remembered(data)
                let asset = AVURLAsset(url: URL(string: "pigeon-memory://video.mp4")!)
                asset.resourceLoader.setDelegate(held, queue: .main)
                loader = held
                player = AVPlayer(playerItem: AVPlayerItem(asset: asset))
            }
        }
    }

    /// Counts as opened from here on.
    private func opened() async -> Bool {
        let open = (try? await model.ask("open_view_once", ["message": message.id], in: message.thread))?["open"]
        if let open, !(open is NSNull), open as? Bool != false { return true }
        failed = true
        return false
    }

    /// Gives a player its video from memory.
    final class Remembered: NSObject, AVAssetResourceLoaderDelegate {
        private let data: Data
        init(_ data: Data) { self.data = data }

        func resourceLoader(_ loader: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest) -> Bool {
            if let about = request.contentInformationRequest {
                about.contentType = UTType.mpeg4Movie.identifier
                about.contentLength = Int64(data.count)
                about.isByteRangeAccessSupported = true
            }
            if let wanted = request.dataRequest {
                let from = min(data.count, Int(wanted.requestedOffset)), to = wanted.requestsAllDataToEndOfResource ? data.count : min(data.count, from + wanted.requestedLength)
                wanted.respond(with: data.subdata(in: from..<to))
            }
            request.finishLoading()
            return true
        }
    }
}

// MARK: Files to be sent

struct SendFiles: View {
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    let files: [URL], spot: Spot, encrypted: Bool
    let reply: AttachmentReply?
    let sent: (AttachmentReply?) -> Void
    let done: () -> Void
    @State private var caption = ""
    @State private var once = false
    @State private var asFiles = false
    @State private var busy = false
    @State private var stills: [URL: UIImage] = [:]
    /// Photos drawn on or cut before sending, by the picked ones.
    @State private var edited: [URL: URL] = [:]
    @AppStorage(Choice.hd) private var hd = false

    private func pictured(_ file: URL) -> Bool { let mime = FileType.mime(file); return mime.hasPrefix("image/") || mime.hasPrefix("video/") }
    private func still(_ file: URL) -> Bool { FileType.mime(file).hasPrefix("image/") && file.pathExtension.lowercased() != "gif" }
    private var photos: Bool { files.contains(where: still) }

    private func edit(_ file: URL) {
        Saving.preview(edited[file] ?? file) { made in
            edited[file] = made
            Task { stills[file] = await Pictures.load(made, edge: 700) }
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            ForEach(files, id: \.self) { file in
                                if pictured(file) {
                                    ZStack {
                                        Color(.secondarySystemFill)
                                        if let still = stills[file] { Image(uiImage: still).resizable().scaledToFill() } else { ProgressView() }
                                        if FileType.mime(file).hasPrefix("video/") { Image(systemName: "play.fill").foregroundStyle(.white).shadow(radius: 3) }
                                    }
                                    .frame(width: files.count == 1 ? 260 : 150, height: files.count == 1 ? 300 : 190).clipShape(RoundedRectangle(cornerRadius: 12))
                                    .overlay(alignment: .topTrailing) { if still(file) { Button { edit(file) } label: {
                                        Image(systemName: "pencil.tip.crop.circle").font(.title2).foregroundStyle(.white, .black.opacity(0.45)).padding(8) }.buttonStyle(.plain).accessibilityLabel("Edit photo") } }
                                } else { Label(file.lastPathComponent, systemImage: "doc.fill").lineLimit(2).frame(width: 200, height: 80) }
                            }
                        }
                    }
                }
                if files.allSatisfy(pictured) {
                    Section { TextField("Add a caption", text: $caption, axis: .vertical).lineLimit(1...4) }
                    Section {
                        if photos && !asFiles { Toggle("HD quality", isOn: $hd) }
                        if encrypted && files.count == 1 && !asFiles { Toggle("View once", isOn: $once) }
                        Toggle("Send as file", isOn: $asFiles)
                    }
                }
            }
            .disabled(busy)
            .overlay { if busy { ProgressView("Preparing…").padding(20).background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14)) } }
            .navigationTitle(files.count == 1 ? "Send" : "Send \(files.count)").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { done(); dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Send", action: send).disabled(busy || files.isEmpty) }
            }
        }
        .interactiveDismissDisabled(busy)
        .task {
            for file in files where pictured(file) {
                stills[file] = FileType.mime(file).hasPrefix("video/") ? await Maker.frame(file) : await Pictures.load(file, edge: 700)
            }
        }
    }

    private func send() {
        guard !busy, !files.isEmpty else { return }
        let reply = reply
        busy = true
        Task {
            var words = caption.trimmingCharacters(in: .whitespacesAndNewlines), missed: String?
            var queued = false
            for file in files {
                do {
                    var made = try await Maker.file(edited[file] ?? file, encrypted: encrypted, hd: hd, asFile: asFiles) { outbox.place($0) }
                    // The words go under the first picture.
                    if !words.isEmpty, made.kind.pictured { made.caption = words; words = "" }
                    made.once = once && encrypted && files.count == 1 && made.kind.pictured && !made.gif
                    outbox.send(Outbox.Item(thread: spot.id, file: made).answering(reply))
                    queued = true
                } catch { missed = (error as? Maker.Trouble)?.words ?? "This file can’t be sent." }
            }
            if !words.isEmpty, missed == nil {
                outbox.send(Outbox.Item(thread: spot.id, text: words).answering(reply))
                queued = true
            }
            if queued { sent(reply) }
            if let missed { Toast.say(missed) }
            busy = false
            done()
            dismiss()
        }
    }
}

// MARK: Forwarding

/// Sends a message, or files another app gave, to the chats one picks.
struct Forward: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    let message: Message?
    let files: [URL]
    var text: String?
    @State private var query = ""
    @State private var found: [Chat] = []
    @State private var sent = Set<String>()
    @State private var busy: String?

    var body: some View {
        NavigationStack {
            List(query.isEmpty ? model.chats : found) { chat in
                HStack {
                    Face(chat: chat.id, name: chat.name, size: 42)
                    VStack(alignment: .leading) {
                        Text(chat.name).lineLimit(1)
                        if !chat.encrypted { Text("Not end-to-end encrypted").font(.caption).foregroundStyle(.secondary) }
                    }
                    Spacer()
                    Button(sent.contains(chat.id) ? "Sent" : busy == chat.id ? "Sending…" : "Send") { send(chat) }
                        .buttonStyle(.bordered).buttonBorderShape(.capsule).tint(Color.pigeon).disabled(busy != nil || sent.contains(chat.id))
                        .accessibilityLabel("Send to \(chat.name)")
                }
            }
            .listStyle(.plain)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search")
            .task(id: query) { found = query.isEmpty ? [] : await model.rows(.chats, query: query)?.rows ?? [] }
            .navigationTitle(message == nil ? "Send to" : "Forward").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }

    private func send(_ chat: Chat) {
        busy = chat.id
        Task {
            defer { busy = nil }
            guard let info = await model.info(chat.id), info.sendKind == 1 || info.sendKind == 2 else { Toast.say("You can’t send to this chat."); return }
            let encrypted = info.sendKind == 2
            if let words = text ?? message.flatMap({ $0.kind.filed ? nil : $0.body.isEmpty ? $0.card?.url : $0.body }) {
                outbox.send(Outbox.Item(thread: chat.id, text: words))
                sent.insert(chat.id)
                return
            }
            if let message, message.kind == .sticker { outbox.send(Outbox.Item(thread: chat.id, copied: [message.thread, message.id])); sent.insert(chat.id); return }
            var urls = files
            if let message { guard let file = await model.media.file(message) else { return }; urls = [file] }
            for url in urls {
                do {
                    var made: OutFile
                    if let message, message.kind == .voice, url.pathExtension == "m4a", let to = outbox.place("m4a") {
                        try FileManager.default.copyItem(at: url, to: to)
                        let facts = await model.media.facts(message)
                        made = OutFile(path: to.path, name: "Voice message.m4a", mime: "audio/mp4", shape: facts.map { [Int($0.seconds)] + $0.bars } ?? [], voice: true)
                    } else { made = try await Maker.file(url, encrypted: encrypted, asFile: message?.kind == .document) { outbox.place($0) } }
                    if let message, message.kind.pictured { made.caption = message.body; if message.kind == .gif && encrypted { made.gif = true } }
                    outbox.send(Outbox.Item(thread: chat.id, file: made))
                    sent.insert(chat.id)
                } catch { Toast.say((error as? Maker.Trouble)?.words ?? "This file can’t be sent.") }
            }
        }
    }
}

// MARK: Saving and sharing

@MainActor enum Saving {
    private static var top: UIViewController? {
        var top = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows).first(where: \.isKeyWindow)?.rootViewController
        while let next = top?.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }

    static func share(_ items: [Any]) {
        guard let top else { return }
        let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
        sheet.popoverPresentationController?.sourceView = top.view
        sheet.popoverPresentationController?.sourceRect = CGRect(x: top.view.bounds.midX, y: top.view.bounds.midY, width: 1, height: 1)
        top.present(sheet, animated: true)
    }

    /// Puts the file of a message on the clipboard, for as long as Android keeps one there.
    static func clip(_ message: Message, _ media: Media) async {
        guard let file = await media.file(message) else { return }
        guard let provider = NSItemProvider(contentsOf: file) else { Toast.say("Couldn’t copy this."); return }
        provider.suggestedName = file.lastPathComponent
        UIPasteboard.general.setItemProviders([provider], localOnly: false, expirationDate: Date().addingTimeInterval(30 * 60))
        Toast.say("Copied")
    }

    /// Shows a file as the system would, or offers to share what it cannot show. With `edited` it can be
    /// drawn on and cut, and the changed copy is given back.
    static func preview(_ file: URL, edited: ((URL) -> Void)? = nil) {
        guard QLPreviewController.canPreview(file as NSURL), let top else { share([file]); return }
        let shown = Shown(file, edited)
        let look = QLPreviewController()
        look.dataSource = shown
        look.delegate = shown
        objc_setAssociatedObject(look, &Shown.key, shown, .OBJC_ASSOCIATION_RETAIN)
        top.present(look, animated: true)
    }

    private final class Shown: NSObject, QLPreviewControllerDataSource, QLPreviewControllerDelegate {
        static var key = 0
        let file: URL, edited: ((URL) -> Void)?
        init(_ file: URL, _ edited: ((URL) -> Void)?) { (self.file, self.edited) = (file, edited) }
        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { file as NSURL }
        func previewController(_ controller: QLPreviewController, editingModeFor previewItem: QLPreviewItem) -> QLPreviewItemEditingMode { edited == nil ? .disabled : .createCopy }
        func previewController(_ controller: QLPreviewController, didSaveEditedCopyOf previewItem: QLPreviewItem, at modifiedContentsURL: URL) {
            // The copy lies in a place that goes away with this screen.
            if let copy = Saving.copy(modifiedContentsURL) { edited?(copy) }
        }
    }

    static func save(_ message: Message, _ media: Media, quiet: Bool = false) async {
        guard let file = await media.file(message, quiet: quiet) else { return }
        let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        guard status == .authorized || status == .limited else { if !quiet { Toast.say("Let Pigeon add photos in Settings to save this.") }; return }
        let video = FileType.mime(file).hasPrefix("video/")
        do {
            try await PHPhotoLibrary.shared().performChanges {
                let request = PHAssetCreationRequest.forAsset()
                request.addResource(with: video ? .video : .photo, fileURL: file, options: nil)
            }
            if !quiet { Toast.say("Saved") }
        } catch { if !quiet { Toast.say("Couldn’t save this.") } }
    }

    /// A copy of a file another place owns.
    nonisolated static func copy(_ url: URL) -> URL? {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let to = folder.appendingPathComponent(url.lastPathComponent)
        guard (try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)) != nil, (try? FileManager.default.copyItem(at: url, to: to)) != nil else { return nil }
        return to
    }
}
