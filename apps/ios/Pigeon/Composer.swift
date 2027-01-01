import CoreLocation
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// What is being written in one chat.
@MainActor final class Draft: ObservableObject {
    @Published var text = ""
    @Published var mentions: [Keep.Mention] = []
    @Published private(set) var replying: Message?
    @Published private(set) var editing: Message?
    @Published var focused = false
    @Published var query: String?
    /// Files picked and not sent yet.
    @Published var picked: [URL] = []
    let hand = MessageBox.Hand()
    private var waitingReply: String?
    private var replySelection = UUID()
    private var before: Keep.Draft?
    /// The message that was being answered before an edit began.
    private var answered: Message?
    private var composed = false
    private weak var owner: Keep?
    private var ownerScope: UUID?
    private var ownerThread: String?
    private var checkpoint: Keep.Draft?

    var words: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    func reply(to message: Message) {
        stopEditing()
        (replying, waitingReply, replySelection, focused) = (message, nil, UUID(), true)
    }
    func stopReplying() { (replying, waitingReply, replySelection) = (nil, nil, UUID()) }

    /// A restored target can be sent even before its message has been read.
    func attachmentReply(in thread: String) -> AttachmentReply? {
        guard editing == nil, let id = replying?.id ?? waitingReply,
              replying == nil || replying?.thread == thread else { return nil }
        return AttachmentReply(thread: thread, id: id, name: replying?.own == true ? "You" : replying?.senderName,
                               text: replying?.short, selection: replySelection)
    }

    // A caption cannot carry mention ranges or replace a message being edited.
    var attachmentCaption: String { editing == nil && mentions.isEmpty ? text : "" }

    func sentCaption(_ original: String) {
        guard !original.isEmpty, attachmentCaption == original else { return }
        text = ""
        query = nil
    }

    /// A preparation that finished later must not take back a newly chosen reply.
    func sentAttachment(_ reply: AttachmentReply?) {
        guard let reply, reply.selection == replySelection, reply.id == (replying?.id ?? waitingReply) else { return }
        stopReplying()
    }

    func edit(_ message: Message) {
        // From one edit to the next, what was written before the first one stays.
        if editing == nil {
            before = Keep.Draft(text: text, mentions: mentions, reply: replying?.id ?? waitingReply)
            answered = replying
        }
        (replying, editing, text, mentions, focused) = (nil, message, message.body, [], true)
        replySelection = UUID()
    }

    func stopEditing() {
        guard editing != nil else { return }
        (editing, text, mentions, replying, before, answered) = (nil, before?.text ?? "", before?.mentions ?? [], answered, nil, nil)
        replySelection = UUID()
    }

    func load(_ keep: Keep, _ thread: String) {
        guard bind(keep, thread), editing == nil, text.isEmpty, mentions.isEmpty, replying == nil, waitingReply == nil,
              checkpoint == nil || checkpoint == kept else { return }
        if let saved = keep.draft(thread) {
            (text, mentions, waitingReply) = (saved.text, saved.mentions, saved.reply)
            replySelection = UUID()
        }
        // An untouched empty composer must never erase an unreadable saved draft on disappear.
        checkpoint = kept
    }

    /// The message a kept draft answers, once the chat was read.
    func found(_ rows: [Message]) {
        guard editing == nil, let id = waitingReply, replying == nil, let message = rows.first(where: { $0.id == id }) else { return }
        (replying, waitingReply) = (message, nil)
    }

    func save(_ keep: Keep, _ thread: String) {
        guard bind(keep, thread), checkpoint != kept else { return }
        checkpoint = kept
        keep.setDraft(kept, thread)
    }

    private var kept: Keep.Draft {
        editing == nil ? Keep.Draft(text: text, mentions: mentions, reply: replying?.id ?? waitingReply) : before ?? Keep.Draft()
    }

    private func bind(_ keep: Keep, _ thread: String) -> Bool {
        if let ownerScope { return owner === keep && ownerScope == keep.scope && ownerThread == thread }
        owner = keep; ownerScope = keep.scope; ownerThread = thread
        return true
    }

    func clear() { (text, mentions, replying, query, waitingReply, replySelection) = ("", [], nil, nil, nil, UUID()) }

    /// Tells the others that something is being typed, where that is on.
    func composing(_ on: Bool, _ model: Model, _ thread: String) {
        let active = on && model.sendingAllowed
        guard active || composed else { return }
        composed = active
        Task { _ = try? await model.ask("composing", ["active": active], in: thread) }
    }
}

/// How a held emoji swells: fast at first, then slower, until it pops.
enum Balloon {
    static let lasts = 5.0, most = 2.05

    static func swelled(_ past: Double) -> Double {
        let left = 1 - min(1, past / lasts)
        return 1 + (most - 1) * (1 - left * left)
    }

    /// The size it is sent in, 1 to 3.
    static func size(_ past: Double) -> Int { min(3, max(1, Int(((swelled(past) - 1) / 0.3).rounded()))) }

    /// Its small shake in degrees, stronger towards the pop.
    static func shake(_ past: Double) -> Double {
        let part = past / lasts
        return (0.5 + 2 * part * part) * sin(past * 2 * .pi / 0.13)
    }
}

/// Measures the same three composer views in one row, or gives the field its own row.
/// Keeping the views mounted preserves the cursor, keyboard, and a held microphone touch.
struct ChatComposerMetrics {
    let width: CGFloat
    let attachments: CGSize
    let action: CGSize
    let minimumFieldWidth: CGFloat
    var fieldHeight: CGFloat = 44

    private var leadingGap: CGFloat { attachments.width > 0 ? 4 : 0 }
    var wrapped: Bool { attachments.width > 0 && width < attachments.width + leadingGap + minimumFieldWidth + 4 + action.width }
    var fieldWidth: CGFloat { max(0, width - action.width - 4 - (wrapped ? 0 : attachments.width + leadingGap)) }
    var height: CGFloat {
        let row = max(fieldHeight, action.height)
        return wrapped ? attachments.height + 4 + row : max(row, attachments.height)
    }
    var attachmentOrigin: CGPoint { CGPoint(x: 0, y: wrapped ? 0 : height - attachments.height) }
    var fieldOrigin: CGPoint { CGPoint(x: wrapped ? 0 : attachments.width + leadingGap, y: height - fieldHeight) }
    var actionOrigin: CGPoint { CGPoint(x: width - action.width, y: height - action.height) }
}

private struct ComposerBarLayout: Layout {
    let minimumFieldWidth: CGFloat
    let direction: LayoutDirection

    private func metrics(_ proposal: ProposedViewSize, _ subviews: Subviews) -> ChatComposerMetrics {
        let attachments = subviews[0].sizeThatFits(.unspecified), action = subviews[2].sizeThatFits(.unspecified)
        let idealWidth = attachments.width + (attachments.width > 0 ? 4 : 0) + minimumFieldWidth + 4 + action.width
        let width = proposal.width.flatMap { $0.isFinite ? max(0, $0) : nil } ?? idealWidth
        var result = ChatComposerMetrics(width: width, attachments: attachments, action: action, minimumFieldWidth: minimumFieldWidth)
        result.fieldHeight = subviews[1].sizeThatFits(ProposedViewSize(width: result.fieldWidth, height: nil)).height
        return result
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let measured = metrics(proposal, subviews)
        return CGSize(width: measured.width, height: measured.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let measured = metrics(ProposedViewSize(width: bounds.width, height: nil), subviews)
        let sizes = [measured.attachments, CGSize(width: measured.fieldWidth, height: measured.fieldHeight), measured.action]
        let origins = [measured.attachmentOrigin, measured.fieldOrigin, measured.actionOrigin]
        for index in subviews.indices {
            let center = origins[index].x + sizes[index].width / 2
            subviews[index].place(at: CGPoint(x: direction == .rightToLeft ? bounds.maxX - center : bounds.minX + center,
                                              y: bounds.minY + origins[index].y + sizes[index].height / 2),
                                 anchor: .center, proposal: ProposedViewSize(sizes[index]))
        }
    }
}

/// The bar a message is written in.
struct Composer: View {
    @ObservedObject private var callMedia = CallMedia.shared
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var keep: Keep
    let spot: Spot
    @ObservedObject var chat: Conversation
    @ObservedObject var draft: Draft
    let look: Look
    @Binding var sheet: ChatSheet?
    let sent: () -> Void
    @StateObject private var recorder = Recorder()
    @StateObject private var finder = PlaceFinder()
    @State private var photos: [PhotosPickerItem] = []
    @State private var choosing = false
    @State private var camera = false
    @State private var files = false
    @State private var open = true
    /// Since when the quick emoji swells, and whether it popped under the finger.
    @State private var swelling: Date?
    @State private var popped = false
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var growing: Task<Void, Never>?
    @State private var asked: Question?
    @State private var linkDraft = LinkDraft.State()
    @Environment(\.scenePhase) private var linkScene
    @Environment(\.colorScheme) private var scheme
    @Environment(\.layoutDirection) private var direction
    @Environment(\.dynamicTypeSize) private var typeSize
    @ScaledMetric(relativeTo: .body) private var minimumFieldWidth: CGFloat = 124

    private var sealed: Bool { chat.kind == 2 }
    private var editingBlocked: Bool {
        guard let message = draft.editing else { return false }
        return !outbox.canQueueAction(in: spot.id) || outbox.changing(message.id, in: spot.id)
    }

    private var linkCandidate: LinkDraft.Candidate? {
        LinkDraft.Candidate(text: draft.text,
                            scope: LinkDraft.Scope(account: model.account, inbox: model.inbox, thread: spot.id),
                            encrypted: sealed, editing: draft.editing != nil, mentions: !draft.mentions.isEmpty,
                            carrying: !draft.picked.isEmpty || recorder.showing,
                            active: !model.demo && !model.hidden && linkScene == .active && model.shows(spot.id) && sheet == nil)
    }

    var body: some View {
        VStack(spacing: 0) {
            if let info = chat.info, info.restricted { Text("You restricted \(info.who)").font(.caption).foregroundStyle(look.footDetailColor).padding(.top, 8) }
            if let query = draft.query, spot.group { People(query: query, members: chat.info?.members ?? [], me: model.account ?? "", look: look) { draft.hand.name($0, $1) } }
            above
            LinkDraftView(candidate: linkCandidate, current: { linkCandidate }, state: $linkDraft, accent: look.mentionColor)
                .foregroundStyle(look.fieldInkColor, look.fieldHintColor)
                .background { if let field = look.field { Color(argb: field) } }
                .environment(\.colorScheme, look.fieldScheme ?? scheme)
            ZStack {
                // The recording bar covers the row; its live microphone is mounted in the overlay below.
                bar.opacity(recorder.showing ? 0 : 1).accessibilityHidden(recorder.showing)
                if recorder.showing { recording.background { composerBackground }.contentShape(Rectangle()) }
            }
        }
        .frame(maxWidth: 720).frame(maxWidth: .infinity)
        .overlayPreferenceValue(VoiceRecordButton.Place.self) { at in
            GeometryReader { space in
                if let at {
                    let rect = space[at]
                    VoiceRecordButton(recorder: recorder, available: chat.kind != nil && !model.hidden && !callMedia.blocked, tint: UIColor(look.footKeyColor),
                                      start: record, released: releaseRecording)
                        .frame(width: rect.width, height: rect.height).position(x: rect.midX, y: rect.midY)
                }
            }
        }
        .background { composerBackground.ignoresSafeArea() }
        .onChange(of: draft.text) { text in
            if !text.isEmpty { withAnimation(.easeOut(duration: 0.15)) { open = false } } else { withAnimation(.easeOut(duration: 0.15)) { open = true } }
            draft.composing(!text.isEmpty && draft.editing == nil, model, spot.id)
            draft.save(keep, spot.id)
        }
        .onChange(of: chat.rows) { draft.found($0) }
        .onAppear { draft.load(keep, spot.id); draft.found(chat.rows) }
        .onChange(of: draft.mentions) { _ in draft.save(keep, spot.id) }
        .onChange(of: draft.replying?.id) { _ in draft.save(keep, spot.id) }
        .onChange(of: keep.readRevision) { _ in draft.load(keep, spot.id); draft.found(chat.rows) }
        .onChange(of: linkScene) { phase in
            if phase == .background { draft.save(keep, spot.id); keep.write() }
        }
        .onChange(of: photos) { items in if !items.isEmpty { photos = []; Task { await take(items) } } }
        .photosPicker(isPresented: $choosing, selection: $photos, maxSelectionCount: 10, matching: .any(of: [.images, .videos]))
        .fileImporter(isPresented: $files, allowedContentTypes: [.item], allowsMultipleSelection: true) { found in
            guard case .success(let urls) = found else { return }
            pick(urls.compactMap(Saving.copy))
        }
        .fullScreenCover(isPresented: $camera) { Camera { pick([$0]) }.ignoresSafeArea() }
        .asking($asked)
        .onChange(of: spot.id) { _ in recorder.discard() }
        .onChange(of: model.account) { _ in recorder.discard() }
        .onChange(of: model.hidden) { if $0 { recorder.discard() } }
        .onChange(of: model.sendingAllowed) { on in
            if !on { if recorder.pending { recorder.discard() } else { recorder.stop() } }
        }
        .onChange(of: chat.kind) { if $0 == nil { recorder.discard() } }
        .onChange(of: draft.editing?.id) {
            if $0 != nil { recorder.discard() }
            draft.save(keep, spot.id)
        }
        .onDisappear { recorder.discard() }
    }

    @ViewBuilder private var composerBackground: some View {
        if let foot = look.foot { Color(argb: foot) }
        else if look.plain { Rectangle().fill(.bar) }
        else { Rectangle().fill(.regularMaterial) }
    }

    private func pick(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        draft.picked = urls
        sheet = .files
    }

    private func take(_ items: [PhotosPickerItem]) async {
        var urls: [URL] = []
        for item in items { if let file = try? await item.loadTransferable(type: Picked.self) { urls.append(file.url) } }
        if urls.count < items.count { Toast.say(urls.isEmpty ? "Couldn’t read this." : "Couldn’t read everything you picked.") }
        pick(urls)
    }

    @ViewBuilder private var above: some View {
        if let message = draft.editing { header("Edit message", message.short) { draft.stopEditing() } }
        else if let message = draft.replying { header("Replying to " + (message.own ? "yourself" : message.senderName ?? "this message"), message.short) { draft.stopReplying() } }
    }

    private func header(_ title: String, _ text: String, close: @escaping () -> Void) -> some View {
        HStack(spacing: 8) {
            if let message = draft.replying { QuoteThumbnail(thread: spot.id, id: message.id) }
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.footnote.bold()).foregroundStyle(look.fieldInkColor).fixedSize(horizontal: false, vertical: true)
                Text(text).font(.footnote).foregroundStyle(look.fieldHintColor).lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: close) { Image(systemName: "xmark").font(.footnote.bold()).frame(width: 44, height: 44).contentShape(Rectangle()) }.accessibilityLabel("Cancel")
        }
        .padding(.leading, 16).padding(.trailing, 8).padding(.top, 4)
        .tint(look.fieldKeyColor)
        .background { if let field = look.field { Color(argb: field) } }
    }

    private var bar: some View {
        ComposerBarLayout(minimumFieldWidth: minimumFieldWidth, direction: direction) {
            attachments
            HStack(alignment: .bottom, spacing: 0) {
                MessageBox(text: $draft.text, mentions: $draft.mentions, query: $draft.query, focused: $draft.focused, accent: UIColor(look.fieldKeyColor),
                           ink: look.fieldInk.map { UIColor(Color(argb: $0)) } ?? .label, mentionInk: UIColor(look.mentionColor), scheme: look.fieldScheme,
                           pasted: { pick($0) }, hand: draft.hand)
                    .frame(minHeight: 44)
                    .background(alignment: .leading) { if draft.text.isEmpty { Text("Message").foregroundStyle(look.fieldHintColor).lineLimit(1).padding(.leading, 12).allowsHitTesting(false).accessibilityHidden(true) } }
                if draft.editing == nil {
                    Button { sheet = .stickers } label: { icon("face.smiling") }.accessibilityLabel("Stickers and GIFs")
                }
            }
            .tint(look.fieldKeyColor)
            .background(look.field.map { Color(argb: $0) } ?? Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 22, style: .continuous))
            Group {
                if draft.words.isEmpty && draft.editing == nil { quick } else {
                    Button(action: send) { icon(draft.editing == nil ? "paperplane.fill" : "checkmark.circle.fill") }.disabled(draft.words.isEmpty || chat.kind == nil || editingBlocked)
                        .accessibilityLabel(draft.editing == nil ? "Send" : "Save")
                        .accessibilityHint(editingBlocked ? "A change is already waiting or this chat can’t queue another action." : "")
                }
            }
        }
        .tint(look.footKeyColor).padding(.horizontal, 8).padding(.vertical, 4)
    }

    private var attachments: some View {
        HStack(spacing: 0) {
            if draft.editing == nil {
                if open {
                    Menu {
                        Button { files = true } label: { Label("File", systemImage: "doc") }
                        if sealed { Button(action: place) { Label("Location", systemImage: "location") } }
                        if chat.kind == 1 { Button { sheet = .contact } label: { Label("Share contact", systemImage: "person.crop.circle") } }
                        if chat.info?.polls == true { Button { sheet = .poll } label: { Label("Poll", systemImage: "chart.bar") } }
                    } label: { icon("plus.circle.fill") }
                    .accessibilityLabel("More")
                    Button { if UIImagePickerController.isSourceTypeAvailable(.camera) { camera = true } } label: { icon("camera.fill") }.accessibilityLabel("Camera")
                    Button { choosing = true } label: { icon("photo.fill") }.accessibilityLabel("Photos and videos")
                    Color.clear.frame(width: 44, height: 44).accessibilityHidden(true)
                        .anchorPreference(key: VoiceRecordButton.Place.self, value: .bounds) { $0 }
                } else {
                    Button { withAnimation(.easeOut(duration: 0.15)) { open = true } } label: { icon("chevron.right") }.accessibilityLabel("Show attachments")
                }
            }
        }
        .fixedSize(horizontal: true, vertical: false)
    }

    private func icon(_ name: String) -> some View { Image(systemName: name).font(.system(size: typeSize.isAccessibilitySize ? 25 : 21)).frame(width: 44, height: 44).contentShape(Rectangle()) }

    /// A tap sends it. Held, it swells like a balloon and is sent in the size it got to; held too long, it pops and
    /// nothing is sent. The sizes and times are those of Android and the desktop.
    private var quick: some View {
        Text(look.emoji).font(.system(size: typeSize.isAccessibilitySize ? 29 : 25)).frame(width: 44, height: 44).contentShape(Rectangle())
            .overlay(alignment: .bottomTrailing) { if let swelling { balloon(swelling) } }
            .gesture(DragGesture(minimumDistance: 0).onChanged { _ in
                guard growing == nil else { return }
                growing = Task {
                    // An encrypted chat takes only the usual size.
                    guard !sealed, await rested(400) else { return }
                    swelling = Date()
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    guard await rested(UInt64(Balloon.lasts * 1000)) else { return }
                    (swelling, popped) = (nil, true)
                    UIImpactFeedbackGenerator(style: .rigid).impactOccurred()
                }
            }.onEnded { drag in
                growing?.cancel()
                let large = swelling.map { Balloon.size(Date().timeIntervalSince($0)) } ?? 0, burst = popped
                (growing, swelling, popped) = (nil, nil, false)
                // Slid away or popped: nothing is sent.
                guard !burst, abs(drag.translation.width) < 60, abs(drag.translation.height) < 60, chat.kind != nil else { return }
                post(Outbox.Item(thread: spot.id, text: look.emoji, size: large))
            })
            .accessibilityElement(children: .ignore).accessibilityLabel("Send \(look.emoji)").accessibilityAddTraits(.isButton)
            .accessibilityAction { post(Outbox.Item(thread: spot.id, text: look.emoji)) }
    }

    /// Whether the finger stayed for so many milliseconds.
    private func rested(_ time: UInt64) async -> Bool {
        try? await Task.sleep(nanoseconds: time * 1_000_000)
        return !Task.isCancelled
    }

    /// Drawn above the button, over the end of the chat.
    private func balloon(_ since: Date) -> some View {
        TimelineView(.animation) { time in
            let past = max(0, time.date.timeIntervalSince(since))
            Text(look.emoji).font(.system(size: 44 * Balloon.most)).fixedSize()
                .rotationEffect(.degrees(still ? 0 : Balloon.shake(past)), anchor: .bottom)
                .scaleEffect(Balloon.swelled(past) / Balloon.most, anchor: .bottomTrailing)
        }
        .offset(y: -48).allowsHitTesting(false).transition(.opacity)
    }

    private var recording: some View {
        let look = self.look.footKeys.map { Look(own: ThemePalette.fill([$0])) } ?? self.look
        return VoiceRecordBar(recorder: recorder, accent: look.accent, ink: look.ownInk, play: {
            guard !model.calls.active else { return }
            model.player.stop()
            recorder.togglePlayback()
        }, send: {
            guard chat.kind != nil, !model.hidden else { recorder.discard(); return }
            guard model.requireSending() else { return }
            if let file = recorder.finish() { postAttachment(file) }
        })
        .foregroundStyle(self.look.footInkColor, self.look.footDetailColor)
        .environment(\.colorScheme, self.look.footScheme ?? scheme)
    }

    private func record(_ mode: VoiceRecordState.Mode) {
        guard chat.kind != nil, draft.editing == nil, !model.hidden, !model.calls.active, !recorder.showing else { return }
        guard model.requireSending() else { return }
        guard let file = outbox.place("m4a") else { Toast.say("Couldn’t start recording."); return }
        model.player.stop()
        draft.focused = false
        recorder.start(at: file, mode: mode)
    }

    private func releaseRecording(_ cancelled: Bool) {
        guard chat.kind != nil, !model.hidden else { recorder.discard(); return }
        if !cancelled && !model.sendingAllowed { recorder.stop(); _ = model.requireSending(); return }
        if let file = recorder.released(cancelled: cancelled) {
            postAttachment(file)
        }
    }

    private func postAttachment(_ file: OutFile) {
        let reply = draft.attachmentReply(in: spot.id)
        guard post(Outbox.Item(thread: spot.id, file: file).answering(reply)) else { return }
        draft.sentAttachment(reply)
        draft.save(keep, spot.id)
    }

    @discardableResult private func post(_ item: Outbox.Item) -> Bool {
        guard outbox.send(item) else { return false }
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        sent()
        return true
    }

    /// The box is empty again at once; the outbox does the rest.
    private func send() {
        guard model.requireSending() else { return }
        // The last emoticon has nothing typed after it.
        if draft.editing == nil, let (range, emoji) = Emoticons.found(draft.text, closed: false, draft.mentions) {
            draft.text = (draft.text as NSString).replacingCharacters(in: range, with: emoji)
        }
        let words = draft.words
        guard !words.isEmpty else { return }
        if words.utf8.count > 20_000 { Toast.say("This message is too long."); return }
        if let message = draft.editing {
            if words == message.body { draft.stopEditing(); return }
            Task {
                if await outbox.act("edit", ["message": message.id, "text": words], message: message.id, in: spot.id, failed: "Couldn’t edit this message."),
                   draft.editing?.id == message.id, draft.words == words { draft.stopEditing() }
            }
            return
        }
        // Names count from the start of what is sent.
        let lead = (draft.text as NSString).range(of: words).location, length = (words as NSString).length
        let mentions = draft.mentions.map { Keep.Mention(person: $0.person, at: $0.at - lead, length: $0.length) }.filter { $0.at >= 0 && $0.at + $0.length <= length }
        let reply = draft.replying
        guard post(Outbox.Item(thread: spot.id, text: words, mentions: mentions, link: linkDraft.sending(for: linkCandidate),
                         reply: reply?.id, replyName: reply?.own == true ? "You" : reply?.senderName, replyText: reply?.short)) else { return }
        linkDraft.clear()
        draft.clear()
        draft.save(keep, spot.id)
    }

    private func place() {
        guard model.requireSending() else { return }
        asked = Question(title: "Send your current location?", text: "Everyone in this chat can see it.", button: "Send") {
            guard model.requireSending() else { return }
            let reply = draft.attachmentReply(in: spot.id)
            guard let found = await finder.find() else { Toast.say("Couldn’t find your location. Check that Pigeon may use it in Settings."); return }
            guard post(Outbox.Item(thread: spot.id, place: [found.latitude, found.longitude]).answering(reply)) else { return }
            draft.sentAttachment(reply)
            draft.save(keep, spot.id)
        }
    }

    /// Who can be named after an "@".
    private struct People: View {
        @Environment(\.dynamicTypeSize) private var typeSize
        let query: String, members: [Info.Member], me: String
        let look: Look
        let choose: (String, String) -> Void

        var body: some View {
            let found = members.filter { $0.id != me && (query.isEmpty || fits($0.shown) || fits($0.name)) }
            let all = query.isEmpty || "everyone".hasPrefix(query.lowercased())
            if !found.isEmpty || all {
                ScrollView {
                    VStack(spacing: 0) {
                        if all { row("everyone", "Mention everyone in this chat", "everyone", "", Image(systemName: "at.circle.fill")) }
                        ForEach(found.prefix(20)) { row($0.shown, $0.name == $0.shown ? "" : $0.name, called($0), $0.id, nil) }
                    }
                }
                .frame(maxHeight: typeSize.isAccessibilitySize ? 280 : 200).fixedSize(horizontal: false, vertical: true)
                .background { if let field = look.field { Color(argb: field) } }
            }
        }

        /// The chat's name for them, unless only their own fits what was typed.
        private func called(_ member: Info.Member) -> String { query.isEmpty || fits(member.shown) || !fits(member.name) ? member.shown : member.name }

        private func row(_ name: String, _ under: String, _ written: String, _ id: String, _ image: Image?) -> some View {
            Button { choose(id, written) } label: {
                HStack {
                    if let image { image.font(.system(size: 30)).foregroundStyle(look.fieldKeyColor).frame(width: 32, height: 32) } else { Face(person: id, name: name, size: 32) }
                    VStack(alignment: .leading, spacing: 0) {
                        Text(name).foregroundStyle(look.fieldInkColor)
                        if !under.isEmpty { Text(under).font(.caption).foregroundStyle(look.fieldHintColor) }
                    }
                    .lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                    Spacer()
                }
                .padding(.horizontal, 16).padding(.vertical, 4).frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }

        private func fits(_ name: String) -> Bool { name.split(separator: " ").contains { $0.range(of: query, options: [.caseInsensitive, .diacriticInsensitive, .anchored]) != nil } }
    }
}

/// A photo or video from the library, as a file of its own.
struct Picked: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { Picked(url: try copy($0.file)) }
        FileRepresentation(importedContentType: .image) { Picked(url: try copy($0.file)) }
    }

    private static func copy(_ file: URL) throws -> URL {
        let to = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: to, withIntermediateDirectories: true)
        let place = to.appendingPathComponent(file.lastPathComponent)
        try FileManager.default.copyItem(at: file, to: place)
        return place
    }
}

/// The system's camera, for a photo or a video.
struct Camera: UIViewControllerRepresentable {
    @Environment(\.dismiss) private var dismiss
    let taken: (URL) -> Void

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let camera = UIImagePickerController()
        camera.sourceType = .camera
        camera.mediaTypes = [UTType.image.identifier, UTType.movie.identifier]
        camera.videoMaximumDuration = 300
        camera.delegate = context.coordinator
        return camera
    }

    func updateUIViewController(_ camera: UIImagePickerController, context: Context) {}
    func makeCoordinator() -> Minder { Minder(self) }

    final class Minder: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let camera: Camera
        init(_ camera: Camera) { self.camera = camera }

        func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
            camera.dismiss()
            if let movie = info[.mediaURL] as? URL { camera.taken(Saving.copy(movie) ?? movie); return }
            guard let image = info[.originalImage] as? UIImage, let data = image.jpegData(compressionQuality: 0.95) else { return }
            let file = FileManager.default.temporaryDirectory.appendingPathComponent("Photo-\(UUID().uuidString.prefix(8)).jpg")
            if (try? data.write(to: file)) != nil { camera.taken(file) }
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { camera.dismiss() }
    }
}

/// Where this device is, once.
@MainActor final class PlaceFinder: NSObject, ObservableObject, CLLocationManagerDelegate {
    private let manager = CLLocationManager()
    private var next: CheckedContinuation<CLLocationCoordinate2D?, Never>?

    func find() async -> CLLocationCoordinate2D? {
        guard next == nil else { return nil }
        manager.delegate = self
        manager.desiredAccuracy = kCLLocationAccuracyNearestTenMeters
        return await withCheckedContinuation { next in
            self.next = next
            if manager.authorizationStatus == .notDetermined { manager.requestWhenInUseAuthorization() } else { manager.requestLocation() }
        }
    }

    private func done(_ place: CLLocationCoordinate2D?) { next?.resume(returning: place); next = nil }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        let status = manager.authorizationStatus
        Task { @MainActor in
            guard self.next != nil else { return }
            if status == .authorizedWhenInUse || status == .authorizedAlways { self.manager.requestLocation() } else if status != .notDetermined { self.done(nil) }
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        let place = locations.last?.coordinate
        Task { @MainActor in self.done(place) }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) { Task { @MainActor in self.done(nil) } }
}
