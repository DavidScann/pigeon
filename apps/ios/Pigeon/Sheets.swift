import AVKit
import Photos
import PhotosUI
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

enum MessageAct: String, CaseIterable {
    case reply, copy, selectText, forward, edit, unsend, share, save, link, pin, unpin, bump, remind, earlier, remove, reactions, anyReaction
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

    private var sendable: Bool { model.sendingAllowed && chat.canReply }
    private var canChange: Bool {
        sendable && outbox.canQueueAction(in: message.thread) && !outbox.changing(message.id, in: message.thread)
    }

    private var rows: [(act: MessageAct, name: String, icon: String)] {
        var out: [(MessageAct, String, String)] = []
        let text = !message.body.isEmpty
        if sendable { out.append((.reply, "Reply", "arrowshape.turn.up.left")) }
        if text || message.kind.filed { out.append((.copy, "Copy", "doc.on.doc")) }
        if text && !message.kind.once && message.kind != .viewOnce && message.kind != .document && message.kind != .audio {
            out.append((.selectText, "Select text", "selection.pin.in.out"))
        }
        if model.sendingAllowed && (text || message.kind.filed) { out.append((.forward, "Forward", "arrowshape.turn.up.right")) }
        if message.own && sendable && message.kind == .text && text { out.append((.edit, "Edit", "pencil")) }
        if message.own && sendable { out.append((.unsend, "Unsend", "arrow.uturn.backward")) }
        if [.image, .camera, .video, .gif].contains(message.kind) { out.append((.save, "Save", "square.and.arrow.down")) }
        if text || message.kind.filed || message.card != nil { out.append((.share, "Share", "square.and.arrow.up")) }
        if let url = message.card?.url, !url.isEmpty { out.append((.link, "Copy link", "link")) }
        if sendable && (chat.info?.removal == 1 || message.id.allSatisfy(\.isNumber)) {
            out.append(message.pinned ? (.unpin, "Unpin", "pin.slash") : (.pin, "Pin", "pin"))
        }
        if sendable && chat.kind == 2 && message.kind != .bumped && !message.kind.once { out.append((.bump, "Bump", "arrow.up.message")) }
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
                    if sendable { reactions.disabled(!canChange) }
                    MessageBody(line: Line(id: message.id, message: message), look: look, tap: { _ in })
                        .allowsHitTesting(false).frame(maxWidth: 300, maxHeight: 260, alignment: message.own ? .bottomTrailing : .topLeading).clipped()
                    VStack(spacing: 0) {
                        ForEach(rows, id: \.act) { row in
                            Button(role: row.act == .remove || row.act == .unsend ? .destructive : nil) { act(row.act, message) } label: {
                                HStack { Text(row.name).multilineTextAlignment(.leading); Spacer(minLength: 8); Image(systemName: row.icon) }
                                    .padding(.horizontal, 16).padding(.vertical, 8).frame(minHeight: 44).contentShape(Rectangle())
                            }
                            .disabled([MessageAct.edit, .unsend, .bump].contains(row.act) && !canChange)
                            if row.act != rows.last?.act { Divider() }
                        }
                    }
                    .frame(idealWidth: 250, maxWidth: 320).background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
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
        return ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 0) {
                ForEach(choices, id: \.self) { emoji in
                    Button { close(); outbox.react(emoji, to: message) } label: {
                        Text(emoji).font(.system(size: 28)).frame(width: 44, height: 44)
                            .background(Emoji.same(emoji, mine) ? look.accent.opacity(0.25) : .clear, in: RoundedRectangle(cornerRadius: 12))
                    }
                    .accessibilityLabel(emoji + (Emoji.same(emoji, mine) ? ", selected" : ""))
                }
                Button { act(.anyReaction, message) } label: {
                    Image(systemName: "plus").font(.headline).frame(width: 32, height: 32).background(Color(.tertiarySystemFill), in: Circle())
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                }
                    .accessibilityLabel("More reactions")
            }
            .padding(.horizontal, 4).padding(.vertical, 4)
        }
        .frame(maxWidth: CGFloat(choices.count + 1) * 44 + 8).frame(height: 52)
        .buttonStyle(.plain).background(Color(.secondarySystemGroupedBackground), in: Capsule())
        .shadow(color: .black.opacity(0.12), radius: 8, y: 2)
    }
}

// MARK: Sheets of a chat

enum ChatSheet: Identifiable {
    case files, selectText(Message), stickers, poll, contact, theme, forward(Message), emoji(Message), reactions(Message), earlier(Message), once(Message), remind(Message)

    var id: String {
        switch self {
        case .files: return "files"
        case .selectText(let message): return "select" + message.id
        case .stickers: return "stickers"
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
        case .selectText(let message): SelectedMessageText(message: message)
        case .files:
            SendFiles(files: draft.picked, spot: spot, encrypted: chat.kind == 2,
                      reply: draft.attachmentReply(in: spot.id), sent: sentAttachment,
                      initialCaption: draft.attachmentCaption, consumed: { original in
                          draft.sentCaption(original)
                          draft.save(keep, spot.id)
                      }) { draft.picked = [] }
        case .stickers: Shelf(spot: spot, encrypted: chat.kind == 2, reply: draft.attachmentReply(in: spot.id),
                              sent: sentAttachment).presentationDetents([.medium, .large]).presentationDragIndicator(.visible)
        case .poll: NewPoll(spot: spot)
        case .contact: ShareContact(spot: spot)
        case .theme: ThemePicker(spot: spot, everyone: chat.info?.theme == true, current: chat.theme)
        case .forward(let message): Forward(message: message, files: [])
        case .emoji(let message):
            EmojiSheet { emoji in
                guard chat.canReply, let current = chat.message(message.id), !current.unsent, !current.event,
                      current.thread == message.thread else { return }
                outbox.react(emoji, to: current)
            }
            .disabled(!outbox.canQueueAction(in: message.thread) || outbox.changing(message.id, in: message.thread))
            .presentationDetents([.height(180), .large]).presentationDragIndicator(.visible)
        case .reactions(let message): ReactionPeople(message: message)
        case .earlier(let message): EarlierTexts(message: message).presentationDetents([.medium, .large]).presentationDragIndicator(.visible)
        case .once(let message): OnceView(message: message)
        case .remind(let message): RemindView(message: message, name: chat.info?.title ?? spot.name).presentationDetents([.medium, .large]).presentationDragIndicator(.visible)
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
            .pigeonGroups()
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
    @ScaledMetric(relativeTo: .title) private var fieldHeight: CGFloat = 50
    var title = "React"
    let choose: (String) -> Void

    var body: some View {
        ScrollView {
            VStack(spacing: 8) {
                Text(title).font(.headline)
                Field { choose($0); dismiss() }.frame(width: 80, height: fieldHeight).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 12))
            }
            .frame(maxWidth: .infinity).padding(16)
        }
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
            field.font = .preferredFont(forTextStyle: .title1)
            field.adjustsFontForContentSizeCategory = true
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
                            VStack(alignment: .leading, spacing: 2) { Text(own ? "You" : one.name); if own { Text("Tap to remove").font(.caption).foregroundStyle(.secondary) } }
                            Spacer()
                            Text(one.emoji).font(.title2)
                        }
                    }
                    .buttonStyle(.plain).disabled(!own).pigeonPhotoRow()
                }
            }
            .pigeonList()
            .overlay { if people == nil { ProgressView() } else if people!.isEmpty { Text("No reactions to show").foregroundStyle(.secondary) } }
            .navigationTitle("Reactions").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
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
            .pigeonGroups()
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
                TextField("Ask a question", text: $question, axis: .vertical).lineLimit(1...3)
                Section("Options") {
                    ForEach(options.indices, id: \.self) { TextField("Option \($0 + 1)", text: $options[$0], axis: .vertical).lineLimit(1...3) }
                    if options.count < 100 { Button("Add option") { options.append("") } }
                }
            }
            .pigeonGroups()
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

/// Use UIKit selection handles without competing with the chat’s reply and long-press gestures.
private struct SelectedMessageText: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var model: Model
    let message: Message
    var body: some View {
        NavigationStack {
            SelectableText(text: message.body)
                .navigationTitle("Select text").navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .privacySensitive()
        .onChange(of: model.hidden) { if $0 { dismiss() } }
    }

    private struct SelectableText: UIViewRepresentable {
        let text: String
        func makeUIView(context: Context) -> UITextView {
            let view = UITextView()
            view.isEditable = false
            view.isSelectable = true
            view.adjustsFontForContentSizeCategory = true
            view.font = .preferredFont(forTextStyle: .body)
            view.textContainerInset = UIEdgeInsets(top: 12, left: 16, bottom: 12, right: 16)
            view.textContainer.lineFragmentPadding = 0
            view.text = text
            view.accessibilityIdentifier = "select-message-text"
            return view
        }
        func updateUIView(_ view: UITextView, context: Context) {
            if view.text != text { view.text = text }
        }
    }
}

/// Keep ephemeral playback in this sheet. An external player could outlive the presentation.
private struct OncePlayer: UIViewControllerRepresentable {
    let player: AVPlayer
    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.allowsPictureInPicturePlayback = false
        controller.player = player
        return controller
    }
    func updateUIViewController(_ controller: AVPlayerViewController, context: Context) {}
}

/// A photo or video that may be seen once. It is held in memory only.
@MainActor struct OnceView: View {
    @EnvironmentObject private var model: Model
    @ObservedObject private var callMedia = CallMedia.shared
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    let message: Message
    @State private var image: UIImage?
    @State private var player: AVPlayer?
    @State private var playback = CallMediaPlayback()
    @State private var loader: Remembered?
    @State private var failed = false
    @State private var closed = false
    @State private var captured = false
    @State private var callBlocked = false

    private var recording: Bool {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.isEmpty || scenes.contains { $0.screen.isCaptured }
    }

    private var visible: Bool { !closed && !captured && !model.hidden && scene == .active }
    private var video: Bool { message.kind != .oncePhoto && message.kind != .replayPhoto }

    private func allowed(_ generation: Int) -> Bool {
        visible && !Task.isCancelled && model.isCurrentAccount(generation) && !recording
    }

    private func clear() {
        closed = true
        playback.stop()
        player = nil; loader = nil; image = nil
    }

    private func close() { clear(); dismiss() }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if captured { Text("Stop screen recording or mirroring, then reopen this message.").foregroundStyle(.white).padding() }
            else if !visible { Color.black }
            else if video && (callBlocked || callMedia.blocked) { Text("End the call, then reopen this video.").foregroundStyle(.white).padding() }
            else if let image { Image(uiImage: image).resizable().scaledToFit() }
            else if let player { OncePlayer(player: player).onAppear { if visible { playback.play() } } }
            else if failed { Text("This can’t be opened right now.").foregroundStyle(.white) }
            else { ProgressView().tint(.white) }
        }
        .privacySensitive()
        .overlay(alignment: .topTrailing) { Button(action: close) { Image(systemName: "xmark").font(.headline).frame(width: 44, height: 44).background(.ultraThinMaterial, in: Circle()) }.padding().accessibilityLabel("Close") }
        .interactiveDismissDisabled(visible && image == nil && player == nil && !failed && !(video && (callBlocked || callMedia.blocked)))
        .onChange(of: scene) { if $0 != .active { close() } }
        .onChange(of: model.hidden) { if $0 { close() } }
        .onChange(of: model.accountGeneration) { _ in close() }
        .onReceive(NotificationCenter.default.publisher(for: CallMedia.blockedNotification)) { _ in
            if video { close() }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { _ in
            if recording { captured = true; clear() }
        }
        .onDisappear { clear(); Task { await model.reload() } }
        .task {
            let generation = model.accountGeneration
            let audioTicket = callMedia.generation
            if recording { captured = true; clear(); return }
            guard allowed(generation) else { return }
            // A blocked video must not be fetched or counted as opened. Photos keep their normal flow.
            guard !video || callMedia.permits(audioTicket) else { callBlocked = true; return }
            guard let text = (try? await model.ask("view_once", ["message": message.id], in: message.thread, slow: true))?.words("bytes"), allowed(generation), let data = Data(base64Encoded: text) else { failed = true; return }
            if message.kind == .oncePhoto || message.kind == .replayPhoto {
                guard let found = await Pictures.load(data, edge: 2400) else { failed = true; return }
                guard allowed(generation), await opened(), allowed(generation) else { return }
                image = found
            } else {
                guard callMedia.permits(audioTicket) else { close(); return }
                guard allowed(generation), await opened(), allowed(generation) else { return }
                guard callMedia.permits(audioTicket) else { close(); return }
                let held = Remembered(data)
                let asset = AVURLAsset(url: URL(string: "pigeon-memory://video.mp4")!)
                asset.resourceLoader.setDelegate(held, queue: .main)
                loader = held
                let next = AVPlayer(playerItem: AVPlayerItem(asset: asset))
                next.allowsExternalPlayback = false
                guard playback.prepare(next, ticket: audioTicket) else { close(); return }
                player = next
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
    @State private var files: [URL]
    let spot: Spot, encrypted: Bool
    let reply: AttachmentReply?
    let sent: (AttachmentReply?) -> Void
    let done: () -> Void
    let consumed: (String) -> Void
    @State private var initialCaption: String
    @State private var caption: String
    @State private var adding: [PhotosPickerItem] = []
    @State private var importing = false

    init(files: [URL], spot: Spot, encrypted: Bool, reply: AttachmentReply?, sent: @escaping (AttachmentReply?) -> Void,
         initialCaption: String, consumed: @escaping (String) -> Void, done: @escaping () -> Void) {
        _files = State(initialValue: files)
        _initialCaption = State(initialValue: initialCaption)
        _caption = State(initialValue: initialCaption)
        self.spot = spot; self.encrypted = encrypted; self.reply = reply
        self.sent = sent; self.consumed = consumed; self.done = done
    }
    @State private var once = false
    @State private var asFiles = false
    @State private var busy = false
    @State private var sending: Task<Void, Never>?
    @State private var stills: [URL: UIImage] = [:]
    /// Photos drawn on or cut before sending, by the picked ones.
    @State private var edited: [URL: URL] = [:]
    @AppStorage(Choice.hd) private var hd = false

    private func pictured(_ file: URL) -> Bool { let mime = FileType.mime(file); return mime.hasPrefix("image/") || mime.hasPrefix("video/") }
    private func still(_ file: URL) -> Bool { FileType.mime(file).hasPrefix("image/") && file.pathExtension.lowercased() != "gif" }
    private var photos: Bool { files.contains(where: still) }
    private var originalFiles: Bool { asFiles || files.contains { !pictured($0) || FileType.mime($0) == "image/gif" } }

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
                        HStack(alignment: .top, spacing: 12) {
                            ForEach(files, id: \.self) { file in
                                VStack(spacing: 4) {
                                    if pictured(file) {
                                        ZStack {
                                            Color(.secondarySystemFill)
                                            if let still = stills[file] { Image(uiImage: still).resizable().scaledToFit() } else { ProgressView() }
                                            if FileType.mime(file).hasPrefix("video/") { Image(systemName: "play.fill").foregroundStyle(.white).shadow(radius: 3) }
                                        }
                                        .frame(width: files.count == 1 ? 224 : 136, height: files.count == 1 ? 216 : 144).clipShape(RoundedRectangle(cornerRadius: 12))
                                        .overlay(alignment: .topTrailing) { if still(file) { Button { edit(file) } label: {
                                            Image(systemName: "pencil.tip.crop.circle").font(.title2).foregroundStyle(.white, .black.opacity(0.45)).frame(width: 44, height: 44).contentShape(Rectangle()) }.buttonStyle(.plain).accessibilityLabel("Edit photo") } }
                                    } else { Label(file.lastPathComponent, systemImage: "doc.fill").lineLimit(2).frame(width: 200, height: 80) }
                                    Button(role: .destructive) {
                                        files.removeAll { $0 == file }
                                        stills[file] = nil; edited[file] = nil
                                        once = false
                                    } label: { Label("Remove", systemImage: "minus.circle").frame(minHeight: 44).contentShape(Rectangle()) }
                                    .buttonStyle(.borderless).accessibilityLabel("Remove " + file.lastPathComponent)
                                }
                            }
                        }
                    }
                    if files.count < 10 {
                        PhotosPicker(selection: $adding, maxSelectionCount: 10 - files.count, selectionBehavior: .ordered, matching: .any(of: [.images, .videos])) {
                            Label("Add photos or videos", systemImage: "photo.badge.plus")
                        }
                    }
                }
                Section {
                    TextField("Add a caption", text: $caption, axis: .vertical).lineLimit(1...4)
                    if originalFiles {
                        Label(FilePrivacy.warning, systemImage: "exclamationmark.shield").font(.footnote)
                    }
                } footer: {
                    if originalFiles { Text(FilePrivacy.disclosure) }
                }
                if !files.isEmpty && (files.allSatisfy(pictured) || encrypted && files.contains { FileType.mime($0).hasPrefix("audio/") }) {
                    Section {
                        if photos && !asFiles { Toggle("HD quality", isOn: $hd) }
                        if encrypted && files.count == 1 && pictured(files[0]) && !asFiles && FileType.mime(files[0]) != "image/gif" {
                            Toggle("View once", isOn: $once)
                            if once && !caption.isEmpty { Text("The caption will be sent as a separate message and will stay in the chat.").font(.footnote) }
                        }
                        Toggle("Send as file", isOn: $asFiles)
                        if encrypted && !asFiles && files.contains(where: { FileType.mime($0).hasPrefix("audio/") }) {
                            Text("Compatible audio will play as a voice message. Other audio will be sent as a file.").font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .disabled(busy || importing)
            .overlay { if busy || importing { ProgressView("Preparing…").padding(20).background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14)) } }
            .pigeonGroups()
            .navigationTitle(files.count == 1 ? "Send" : "Send \(files.count)").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { sending?.cancel(); done(); dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Send", action: send).disabled(busy || importing || !adding.isEmpty || files.isEmpty) }
            }
        }
        .interactiveDismissDisabled(busy)
        .onDisappear { sending?.cancel() }
        .task(id: adding) {
            guard !adding.isEmpty else { return }
            importing = true
            defer { importing = false }
            var additions: [URL] = []
            for item in adding {
                if let picked = try? await item.loadTransferable(type: Picked.self) { additions.append(picked.url) }
                guard !Task.isCancelled else { return }
            }
            if additions.count < adding.count { Toast.say("Couldn’t read everything you picked.") }
            if !additions.isEmpty { once = false; files += additions }
            adding = []
        }
        .task(id: files) {
            for file in files where pictured(file) && stills[file] == nil {
                stills[file] = FileType.mime(file).hasPrefix("video/") ? await Maker.frame(file) : await Pictures.load(file, edge: 700)
            }
        }
    }

    private func send() {
        guard !busy, !files.isEmpty, outbox.model?.requireSending() != false else { return }
        let reply = reply
        let box = outbox, context = outbox.fileContext, thread = spot.id
        let sources = files.map { edited[$0] ?? $0 }
        let caption = caption, encrypted = encrypted, asFiles = asFiles, once = once, hd = hd
        busy = true
        sending = Task {
            defer { busy = false; sending = nil }
            let selection: PhotoBatch.Selection
            do {
                selection = try await PhotoBatch.prepare(sources, caption: caption, encrypted: encrypted,
                    replying: reply != nil, asFiles: asFiles, once: once,
                    place: { box.fileContext == context ? box.place($0) : nil },
                    make: { file, place in try await Maker.file(file, encrypted: encrypted, hd: hd, asFile: asFiles, room: place) },
                    failure: { ($0 as? Maker.Trouble)?.words ?? "This file can’t be sent." })
            } catch { return }
            guard !Task.isCancelled, box.fileContext == context else {
                selection.discard()
                return
            }
            // Android gives the first queued file the quote; the remaining selection leaves it consumed.
            let prepared = selection.files.enumerated().map { index, file in
                Outbox.Item(thread: thread, file: file).answering(index == 0 ? reply : nil)
            }
            if !prepared.isEmpty && !box.sendFiles(prepared) { selection.discard(); return }
            if !selection.text.isEmpty,
               !box.send(Outbox.Item(thread: thread, text: selection.text).answering(selection.files.isEmpty ? reply : nil)) { return }
            if !selection.files.isEmpty || !selection.text.isEmpty {
                if !selection.text.isEmpty || selection.files.contains(where: { !$0.caption.isEmpty }) { consumed(initialCaption) }
                sent(reply)
            }
            if let problem = selection.problem { Toast.say(problem) }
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
    @Environment(\.dynamicTypeSize) private var typeSize
    let message: Message?
    let files: [URL]
    var text: String?
    var asFiles = false
    var caption = ""
    @State private var query = ""
    @StateObject private var flow = ForwardFlow()

    var body: some View {
        NavigationStack {
            List {
                if !model.sendingAllowed { Text("Turn on Allow sending in Settings to forward messages.").font(.footnote) }
                ChatPages(list: .chats, query: query, empty: "No matching chats") { chat in
                    PigeonLine {
                        HStack(spacing: 10) {
                            Face(chat: chat.id, name: chat.name, size: 40)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(chat.name).lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                                if !flow.line(chat.id).isEmpty {
                                    Text(flow.line(chat.id)).font(.caption).foregroundStyle(flow.state(chat.id) == .unknown || flow.state(chat.id) == .failed || flow.state(chat.id) == .refused ? Color.red : Color.secondary)
                                } else if !chat.encrypted { Text("Not end-to-end encrypted").font(.caption).foregroundStyle(.secondary) }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        Button { flow.press(chat.id, encrypted: chat.encrypted) } label: {
                            Text(flow.button(chat.id)).frame(minWidth: 44, minHeight: 32)
                        }
                            .buttonStyle(.bordered).buttonBorderShape(.capsule).tint(Color.pigeon).disabled(!model.sendingAllowed || !flow.canSend(chat.id))
                            .accessibilityLabel(flow.button(chat.id) + " to " + chat.name)
                    }
                    .pigeonPhotoRow()
                }
            }
            .pigeonList()
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search")
            .onAppear { flow.configure(model: model, outbox: outbox, message: message, files: files, text: text, asFiles: asFiles, caption: caption) }
            .onDisappear { flow.close() }
            .navigationTitle(message == nil ? "Send to" : "Forward").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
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
    static func clip(_ message: Message, _ media: Media, allowed: () -> Bool = { true }) async {
        guard let file = await media.file(message), allowed() else { return }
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

    private final class Shown: NSObject, QLPreviewControllerDataSource, @preconcurrency QLPreviewControllerDelegate {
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

    @discardableResult
    static func save(_ message: Message, _ media: Media, quiet: Bool = false, autoSave: AutoSaveGuard? = nil,
                     allowed: () -> Bool = { true }) async -> AutoSave.Result {
        if let autoSave, !(await autoSave.allows()) { return .retry }
        guard let file = await media.file(message, quiet: quiet, automatic: autoSave != nil), allowed() else { return .retry }
        if let autoSave, !(await autoSave.allows()) { return .retry }
        let mime = FileType.mime(file)
        if autoSave != nil && !AutoSave.still(mime, ending: FileType.ending(file)) { return .skipped }
        let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        guard allowed() else { return .retry }
        guard status == .authorized || status == .limited else { if !quiet { Toast.say("Let Pigeon add photos in Settings to save this.") }; return .retry }
        if let autoSave, !(await autoSave.allows()) { return .retry }
        let video = mime.hasPrefix("video/")
        let committed = AutoSaveCommit()
        do {
            try await PHPhotoLibrary.shared().performChanges {
                guard autoSave?.mayCommit() != false else { return }
                let request = PHAssetCreationRequest.forAsset()
                request.addResource(with: video ? .video : .photo, fileURL: file, options: nil)
                committed.mark()
            }
            guard committed.made else { return .retry }
            if !quiet { Toast.say("Saved") }
            return .saved
        } catch { if !quiet { Toast.say("Couldn’t save this.") }; return .retry }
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
