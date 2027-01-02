import SwiftUI

struct ChatView: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var restore: HistoryRestore
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var looks: Looks
    @EnvironmentObject private var keep: Keep
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.scenePhase) private var scene
    let spot: Spot
    @StateObject private var chat: Conversation
    @StateObject private var touches = Touches()
    // This screen owns the draft. Only the composer and its sheets observe keystrokes.
    @State private var draft = Draft()
    @State private var held: Message?
    @State private var viewed: Message?
    @State private var sheet: ChatSheet?
    @State private var queued: PendingActionsViewScope?
    @State private var asked: Question?
    @State private var tapped: String?
    @State private var atEnd = false
    @State private var readPresented = false
    @State private var expandedCall = false
    @State private var readLayoutGeneration = 0
    @State private var readSpace = UUID()
    @State private var readJumping: Bool
    @State private var jumpToken = UUID()
    /// Whose name in a message was tapped.
    private var tagged: Person? { chat.sender }

    init(spot: Spot) {
        self.spot = spot
        _chat = StateObject(wrappedValue: Conversation(spot))
        _readJumping = State(initialValue: spot.jump != nil)
    }

    private var look: Look {
        let theme = keep.saved.themes?[spot.id] ?? chat.theme ?? 0
        var look = Look.usual
        if let color = keep.saved.colors?[spot.id] { look = Look(color: color) }
        else if theme > 0, let found = looks.theme(theme) { look = Look(found, dark: scheme == .dark) }
        else if let color = chat.color, color != 0 { look = Look(color: color) }
        if let photo = keep.saved.photos?[spot.id] { look = look.over(photo: photo) }
        look.emoji = keep.saved.emoji?[spot.id] ?? chat.emoji ?? "👍"
        return look
    }

    private var title: String { chat.info?.title ?? spot.name }
    private var writable: Bool { model.sendingAllowed && chat.canReply }
    private var themeLoadKey: ThemeLoadKey {
        ThemeLoadKey(id: keep.saved.colors?[spot.id] == nil ? keep.saved.themes?[spot.id] ?? chat.theme : nil,
                     revision: looks.revision, session: model.session, online: model.online, sparing: model.sparing,
                     active: scene == .active && !model.hidden)
    }
    private var readContext: ReadVisibility.Context {
        .init(presented: readPresented, foreground: scene == .active, unlocked: !model.hidden,
              shown: model.shows(spot.id), covered: held != nil || viewed != nil || sheet != nil || asked != nil || queued != nil
                || expandedCall || model.calls.presented != nil
                || chat.people != nil || tagged != nil || chat.editingContact || model.incomingCompose
                || model.invited != nil || model.recipient != nil || model.given != nil,
              jumping: readJumping)
    }

    private var historyGap: Conversation.Gap? {
        readPresented && !readJumping && scene == .active && model.online && model.shows(spot.id) ? chat.gap : nil
    }

    private var restoredSession: Int? {
        guard (chat.info?.encrypted ?? spot.encrypted), chat.loaded, !chat.inHistory,
              restore.status?.stage == .joined, model.online, model.encryption == "online",
              readContext.allowed, model.historyReady else { return nil }
        return model.session
    }

    var body: some View {
        let look = look
        ScrollViewReader { proxy in
            list(look, proxy)
                .background { Backdrop(look: look) }
                .overlay(alignment: .bottomTrailing) { latest(proxy) }
                .safeAreaInset(edge: .bottom, spacing: 0) { bottom(look, proxy) }
                .onAppear { touches.reply = { id in if writable, let message = chat.message(id), !message.unsent, !message.event { draft.reply(to: message) } } }
                .onChange(of: chat.loaded) { _ in Task { await jump(spot.jump, proxy, initial: true) } }
                .environment(\.jump) { id in Task { await jump(id, proxy) } }
        }
        .overlay { if let held { MessageActions(message: held, chat: chat, look: look, close: { self.held = nil }, act: act) } }
        .toolbar { heading }
        .toolbarBackground(look.bar.map { Color(argb: $0) } ?? Color(.systemBackground), for: .navigationBar)
        .toolbarBackground(look.bar == nil ? .automatic : .visible, for: .navigationBar)
        .toolbarColorScheme(look.barScheme, for: .navigationBar)
        .tint(look.keyColor)
        .navigationBarTitleDisplayMode(.inline)
        .environmentObject(touches)
        .environmentObject(chat)
        .task(id: [model.revision, looks.revision]) { await chat.read(model) }
        .task(id: historyGap) { if let gap = historyGap { await chat.fill(gap, model) } }
        .task(id: restoredSession) {
            if let session = restoredSession { await chat.openRestoredHistory(model, session: session) }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if let gap = historyGap {
                Group {
                    if chat.failedGap == gap {
                        Button("Couldn’t load surrounding messages. Retry") { Task { await chat.fill(gap, model) } }
                    } else { ProgressView("Loading surrounding messages…") }
                }
                .font(.footnote).padding(8).frame(maxWidth: .infinity).background(.regularMaterial)
            }
        }
        .task(id: themeLoadKey) { if themeLoadKey.active { await looks.load(needing: themeLoadKey.id) } }
        .safeAreaInset(edge: .top, spacing: 0) { themeNotice }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                KeepWarning()
                if chat.readFailed {
                    ReadRetry(title: "Couldn’t load messages") { await chat.read(model) }
                        .padding(.horizontal, 12).background(.regularMaterial)
                }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) { expiryNotice }
        .onReceive(model.calls.$presented) { expandedCall = $0 != nil }
        .onChange(of: readContext) { context in
            trackReadPresentation()
            if context.allowed { Task { await chat.read(model) } }
        }
        .onAppear { readPresented = true; trackReadPresentation(); open() }
        .onDisappear {
            readPresented = false
            trackReadPresentation()
            draft.save(keep, spot.id)
            draft.composing(false, model, spot.id)
            touches.reply = { _ in }
            touches.hold = { _ in }
            touches.twice = { _ in }
            touches.ground = {}
        }
        .fullScreenCover(item: $viewed) { message in
            Viewer(start: message, chat: chat, reply: { if let target = chat.mediaReply($0.id) { draft.reply(to: target) } })
        }
        .sheet(item: $chat.people) { ReactionPeople(message: $0) }
        .sheet(item: $sheet) { ChatSheets(sheet: $0, spot: spot, chat: chat, draft: draft) }
        .sheet(item: $queued) { PendingActionsView(scope: $0, thread: spot.id, name: title) }
        .asking($asked)
        .environment(\.openURL, OpenURLAction { url in
            if let id = TextStyle.person(in: url) { Task { await tag(id) }; return .handled }
            return model.follow(url) ? .handled : .systemAction
        })
        .confirmationDialog(tagged?.name ?? "", isPresented: Binding { tagged != nil } set: { if !$0 { chat.sender = nil } }, titleVisibility: .visible, presenting: tagged) { person in
            if person.id != model.account { Button("Send message") { Task { await Groups.message(model, person.id, person.name) } } }
            Button("View profile") { model.path.append(.person(person.id, person.name)) }
        }
    }

    /// The short menu at someone's name in a message.
    private func tag(_ id: String) async {
        let member = chat.info?.members.first { $0.id == id }
        let name = (try? await model.ask("person", ["person": id]))?.words("name")
        chat.sender = Person(["id": id, "name": name ?? member?.shown as Any])
    }

    private func open() {
        draft.load(keep, spot.id)
        touches.hold = { id in
            guard let message = chat.message(id), !message.event, !message.unsent else { return }
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            held = message
        }
        touches.ground = {
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            sheet = .theme
        }
        touches.twice = { id in
            guard writable, let message = chat.message(id), !message.event, !message.unsent else { return }
            outbox.react("❤️", to: message)
        }
        Task { await model.tellPresence() }
    }

    // MARK: The messages

    private func trackReadPresentation() {
        // Require a new layout even when a stationary chat becomes active or uncovered again.
        readLayoutGeneration += 1
        chat.readPresentation(readContext, generation: readLayoutGeneration, model)
    }

    /// The list is turned upside down, so it opens at the newest message and grows upward.
    private func list(_ look: Look, _ proxy: ScrollViewProxy) -> some View {
        let saved = Set(chat.rows.prefix(40).map(\.id))
        let waiting = outbox.items(spot.id).filter { item in !(item.saved.map(saved.contains) ?? false) }
        let readHead = chat.readHead
        let first = chat.lines.first?.id, last = chat.lines.last?.id
        let prefetch = chat.lines.isEmpty ? nil : chat.lines[max(0, chat.lines.count - 12)].id
        let boundary = chat.rows.last?.id
        return ScrollView {
            LazyVStack(spacing: 0) {
                Color.clear.frame(height: 6).id("end").readVisibilityFrame(.end, in: readSpace)
                if let id = chat.newerAnchor { historyButton("Newer messages", id, proxy) }
                if !chat.inHistory, let names = model.typing[spot.id] { TypingRow(names: names, spot: spot).turned() }
                ForEach((chat.inHistory ? [] : waiting).reversed()) { PendingRow(item: $0, look: look).turned() }
                ForEach(chat.lines) { line in
                    MessageRow(line: line, look: look, group: spot.group, latest: !chat.inHistory && line.id == first && waiting.isEmpty,
                               shown: tapped == line.id, tap: { tap(line, $0) })
                        .equatable()
                        .turned()
                        .id(line.id)
                        .readVisibilityFrame(readHead.flatMap { line.ids.contains($0.id) ? .head($0) : nil }, in: readSpace)
                        .onAppear {
                            if line.id == prefetch || line.id == last, let boundary {
                                Task { await chat.reachedTop(model, after: boundary) }
                            }
                        }
                }
                if let id = chat.olderAnchor { historyButton("Older messages", id, proxy) }
                if chat.fetching { ProgressView().padding() }
                if chat.loaded && chat.lines.isEmpty {
                    if chat.inHistory { Text("This message is unavailable.").padding().turned() }
                    else if waiting.isEmpty { beginning.turned() }
                }
                if chat.loaded && !chat.inHistory && (chat.info?.encrypted ?? spot.encrypted) {
                    historyAction.turned()
                } else if !chat.inHistory && chat.historyUnavailable && model.online {
                    Button("Retry loading older messages") { Task { await chat.reachedTop(model) } }
                        .buttonStyle(.bordered).padding(.vertical, 8).turned()
                }
            }
            .padding(.horizontal, 10)
            .frame(maxWidth: 720).frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .readVisibilityViewport(generation: readLayoutGeneration)
        .coordinateSpace(name: readSpace)
        .onPreferenceChange(ReadVisibilityPreference.self) { layout in
            if atEnd != layout.atEnd { atEnd = layout.atEnd }
            chat.readLayout(layout, model)
        }
        .turned()
        .overlay { if !chat.loaded && !chat.readFailed { ProgressView() } }
    }

    private var beginning: some View {
        VStack(spacing: 8) {
            Face(chat: spot.id, name: title, size: 64)
            Text(title).font(.title3.bold())
            Text((chat.info?.encrypted ?? spot.encrypted) ? "Messages and calls are end-to-end encrypted." : "No messages here yet")
                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .padding(.horizontal, 24).padding(.vertical, 20).frame(maxWidth: .infinity)
    }

    @ViewBuilder private var historyAction: some View {
        if restore.status?.needsAttention == true || model.encryption == "failed" ||
            (model.online && !model.historyReady) || (chat.lines.isEmpty && restore.status?.stage != .joined) {
            Button { model.path.append(.restore) } label: {
                Label("Restore chat history", systemImage: "lock.shield")
            }.buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(Color.pigeon)
                .accessibilityIdentifier("chat.restore").frame(minHeight: 44).padding(.vertical, 8)
        } else if chat.historyUnavailable, let session = restoredSession {
            Button("Retry loading older messages") {
                Task { await chat.openRestoredHistory(model, session: session, retry: true) }
            }.buttonStyle(.bordered).buttonBorderShape(.capsule).frame(minHeight: 44).padding(.vertical, 8)
        }
    }

    @ViewBuilder private func latest(_ proxy: ScrollViewProxy) -> some View {
        if (!atEnd || chat.inHistory) && chat.loaded {
            Button { showLatest(proxy) } label: {
                Image(systemName: "chevron.down").font(.headline).frame(width: 44, height: 44).background(.regularMaterial, in: Circle())
            }
            .padding(12).accessibilityLabel("Jump to latest message")
        }
    }

    private func showLatest(_ proxy: ScrollViewProxy) {
        let token = UUID()
        jumpToken = token
        chat.marked = nil
        Task {
            guard jumpToken == token else { return }
            let loaded = await chat.latest(model)
            guard jumpToken == token else { return }
            readJumping = false
            trackReadPresentation()
            guard loaded else { Toast.say("Couldn’t load recent messages."); return }
            withAnimation { proxy.scrollTo("end", anchor: .bottom) }
        }
    }

    private func historyButton(_ label: String, _ id: String, _ proxy: ScrollViewProxy) -> some View {
        Button { Task { await jump(id, proxy, moveWindow: true) } } label: {
            Text(label).frame(maxWidth: .infinity, minHeight: 44).contentShape(Rectangle())
        }.padding(.vertical, 4).turned()
    }

    private func jump(_ id: String?, _ proxy: ScrollViewProxy, moveWindow: Bool = false, initial: Bool = false) async {
        guard let id, chat.loaded else { return }
        let token = UUID()
        jumpToken = token
        chat.marked = nil
        readJumping = true
        trackReadPresentation()
        defer { if jumpToken == token { readJumping = false; trackReadPresentation() } }
        let unread = initial && id == spot.firstUnread
        let found = unread ? chat.message(id) != nil : await chat.find(id, model, moveWindow: moveWindow)
        guard jumpToken == token else { return }
        if unread && !found { return } // An expired divider falls back to the current chat.
        guard found, let line = chat.line(of: id) else { Toast.say("Couldn’t load this message."); return }
        try? await Task.sleep(nanoseconds: 80_000_000)
        guard jumpToken == token, readPresented, model.shows(spot.id) else { return }
        if unread { proxy.scrollTo(line, anchor: .center); return }
        if initial && spot.replyOnOpen {
            guard let target = chat.mediaReply(id) else { Toast.say("Can’t reply to this message."); return }
            draft.reply(to: target)
        }
        withAnimation { proxy.scrollTo(line, anchor: .center) }
        chat.marked = line
        try? await Task.sleep(nanoseconds: 1_400_000_000)
        if jumpToken == token { withAnimation { chat.marked = nil } }
    }

    private func tap(_ line: Line, _ message: Message) {
        if message.kind.pictured && !message.unsent { viewed = message }
        else if message.kind.once && !message.kind.viewed { sheet = .once(message) }
        else { withAnimation(.easeOut(duration: 0.15)) { tapped = tapped == line.id ? nil : line.id } }
    }

    // MARK: Around them

    @ViewBuilder private var themeNotice: some View {
        if let id = themeLoadKey.id, id > 0, looks.theme(id) == nil, let issue = looks.themeIssues[id] {
            PigeonLine {
                Label(issue, systemImage: "paintpalette").frame(maxWidth: .infinity, alignment: .leading)
                Button { Task { await looks.load(needing: id, retry: true) } } label: {
                    Text("Retry").frame(minWidth: 44, minHeight: 44)
                }.disabled(!model.online)
                    .accessibilityIdentifier("chat.theme.retry")
            }
            .font(.footnote).padding(.horizontal, 16).padding(.vertical, 4).background(.regularMaterial)
        } else if !look.picture.isEmpty, looks.pictures[look.picture] == nil, let issue = looks.pictureIssues[look.picture] {
            PigeonLine {
                Text(issue).frame(maxWidth: .infinity, alignment: .leading)
                Button { Task { await looks.want(look.picture, theme: look.theme, automatic: false) } } label: {
                    Text("Load background").frame(minHeight: 44)
                }.disabled(!model.online).accessibilityIdentifier("chat.theme.background.load")
            }
            .font(.footnote).padding(.horizontal, 16).padding(.vertical, 4).background(.regularMaterial)
        }
    }

    @ViewBuilder private var expiryNotice: some View {
        if let info = chat.info, let line = ChatExpiry.notice(setting: info.timer, disappearing: info.disappearing) {
            Label(line, systemImage: "timer")
                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .padding(8).frame(maxWidth: .infinity).background(.regularMaterial)
                .accessibilityIdentifier("chat.expiry.notice")
        }
    }

    @ToolbarContentBuilder private var heading: some ToolbarContent {
        ToolbarItem(placement: .principal) {
            NavigationLink(value: Page.details(spot)) {
                HStack(spacing: 8) {
                    if !typeSize.isAccessibilitySize { Face(chat: spot.id, name: title, size: 32, dot: true) }
                    VStack(alignment: .leading, spacing: 0) {
                        Text(title).font(.subheadline.bold()).lineLimit(1).foregroundStyle(look.barInk.map { Color(argb: $0) } ?? .primary)
                        if !under.isEmpty && !typeSize.isAccessibilitySize { Text(under).font(.caption2).foregroundStyle(look.barDetail.map { Color(argb: $0) } ?? .secondary).lineLimit(1) }
                    }
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: 260, minHeight: 44, alignment: .leading).contentShape(Rectangle())
            }
            .buttonStyle(.plain).accessibilityValue(typeSize.isAccessibilitySize ? under : "").accessibilityHint("Chat info")
        }
        ToolbarItemGroup(placement: .navigationBarTrailing) {
            if let info = chat.info, info.single || info.plainGroup || info.sealedGroup, !info.held, !info.blocked, !info.restricted {
                Button { asked = .call(model: model, spot: spot, info: info, video: false, name: title) } label: { Image(systemName: "phone.fill") }.accessibilityLabel("Audio call")
                Button { asked = .call(model: model, spot: spot, info: info, video: true, name: title) } label: { Image(systemName: "video.fill") }.accessibilityLabel("Video call")
            }
        }
    }

    private var under: String {
        if let active = model.active[spot.id], !spot.group {
            let words = Words.active(until: active.until, last: active.last)
            if !words.isEmpty { return words }
        }
        return spot.encrypted ? "End-to-end encrypted" : ""
    }

    @ViewBuilder private func bottom(_ look: Look, _ proxy: ScrollViewProxy) -> some View {
        VStack(spacing: 0) {
            PendingActionsChatStatus(thread: spot.id) {
                queued = PendingActionsViewScope(generation: model.accountGeneration, context: outbox.fileContext)
            }
            if let info = chat.info, info.held { RequestBar(spot: spot, info: info, ask: $asked) }
            else if let kind = chat.kind, let closed = Words.closed(kind) {
                VStack(spacing: 6) {
                    Text(closed).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                    if chat.info?.unblock == true { Button("Unblock") { Task { await model.change("block", ["block": false], in: spot.id, done: "Unblocked") } } }
                }
                .frame(maxWidth: .infinity).padding(.horizontal, 16).padding(.vertical, 8).background(.bar)
            } else {
                VStack(spacing: 0) {
                    if !model.sendingAllowed {
                        Label("Sending is off. Enable it in Menu → Settings.", systemImage: "pause.circle")
                            .font(.footnote).padding(8).frame(maxWidth: .infinity).background(.bar)
                            .accessibilityIdentifier("chat.sending-off")
                    }
                    Composer(spot: spot, chat: chat, draft: draft, look: look, sheet: $sheet) { showLatest(proxy) }
                }
            }
        }
    }

    // MARK: Actions

    private func act(_ action: MessageAct, _ message: Message) {
        held = nil
        switch action {
        case .reply: draft.reply(to: message)
        case .selectText: sheet = .selectText(message)
        case .copy:
            // The words of a document are only its name.
            if message.body.isEmpty || message.kind == .document || message.kind == .audio { Task { await Saving.clip(message, model.media) } } else { UIPasteboard.general.string = message.body }
        case .forward: sheet = .forward(message)
        case .edit: draft.edit(message)
        case .unsend: asked = Question(title: "Unsend for everyone?", text: "Others may have already seen or forwarded this message.", button: "Unsend", danger: true) {
            await outbox.act("unsend", ["message": message.id], message: message.id, in: spot.id, failed: "Couldn’t unsend this message.") }
        case .share: share(message)
        case .save: Task { await Saving.save(message, model.media) }
        case .link: UIPasteboard.general.string = message.card?.url
        case .pin: asked = Question(title: "Pin message?", text: "Everyone in the chat can see pinned messages. You can see and unpin messages from the chat details.", button: "Pin") {
            await model.change("pin", ["message": message.id, "pin": true], in: spot.id, done: "Pinned") }
        case .unpin: asked = Question(title: "Unpin message?", text: "", button: "Unpin") {
            await model.change("pin", ["message": message.id, "pin": false], in: spot.id, done: "Unpinned") }
        case .bump: Task { await outbox.act("bump", ["message": message.id], message: message.id, in: spot.id, failed: "Couldn’t bump this message.") }
        case .earlier: sheet = .earlier(message)
        case .remind: sheet = .remind(message)
        case .remove:
            let account = chat.info?.removal == 1
            asked = Question(title: account ? "Remove for you?" : "Remove from this device?",
                text: (account ? "This removes the message from your account on all your devices." : "This will remove the message from your devices.")
                    + " Other people keep their copy. You can’t undo this.", button: "Remove", danger: true) {
                guard (try? await model.ask("remove", ["message": message.id], in: spot.id, slow: true)) != nil else { Toast.say("Couldn’t remove this message."); return }
                await model.reload()
            }
        case .reactions: sheet = .reactions(message)
        case .anyReaction: sheet = .emoji(message)
        }
    }

    private func share(_ message: Message) {
        Task {
            if message.kind.filed {
                if let file = await model.media.file(message) { Saving.share([file]) }
            } else { Saving.share([[message.body, message.card.map { message.body.contains($0.url) ? "" : $0.url } ?? ""].filter { !$0.isEmpty }.joined(separator: "\n")]) }
        }
    }
}

extension View {
    /// Upside down, and back again for what is in it.
    func turned() -> some View { rotationEffect(.degrees(180)).scaleEffect(x: -1, y: 1) }
}

private struct JumpKey: EnvironmentKey { static let defaultValue: (String) -> Void = { _ in } }
extension EnvironmentValues { var jump: (String) -> Void { get { self[JumpKey.self] } set { self[JumpKey.self] = newValue } } }

/// Something asked before it is done.
struct Question: Identifiable {
    let id = UUID()
    let title, text, button: String
    var danger = false
    let yes: () async -> Void

    init(title: String, text: String, button: String, danger: Bool = false, yes: @escaping () async -> Void) {
        (self.title, self.text, self.button, self.danger, self.yes) = (title, text, button, danger, yes)
    }

    /// Unsupported paths keep the external handoff, with its own explicit consent.
    @MainActor static func call(video: Bool, name: String) -> Question {
        Question(title: video ? "Video call" : "Audio call", text: "This call is unavailable in Pigeon. Open Meta’s Messenger and call \(name) there?", button: "Open Messenger") {
            guard let app = URL(string: "fb-messenger://threads") else { return }
            if await !UIApplication.shared.open(app) { Toast.say("Messenger isn’t installed.") }
        }
    }
}

extension View {
    func asking(_ question: Binding<Question?>) -> some View {
        alert(question.wrappedValue?.title ?? "", isPresented: Binding { question.wrappedValue != nil } set: { if !$0 { question.wrappedValue = nil } }, presenting: question.wrappedValue) { asked in
            Button("Cancel", role: .cancel) {}
            Button(asked.button, role: asked.danger ? .destructive : nil) { Task { await asked.yes() } }
        } message: { Text($0.text) }
    }
}

/// What lies behind the messages of a chat with a theme.
struct Backdrop: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var looks: Looks
    @Environment(\.accessibilityReduceMotion) private var still
    @Environment(\.scenePhase) private var scene
    let look: Look
    var preview = false

    private var loadKey: ThemeLoadKey {
        ThemeLoadKey(id: look.theme, revision: looks.revision, session: model.session, online: model.online,
                     sparing: model.sparing, active: scene == .active && !model.hidden)
    }

    var body: some View {
        ZStack {
            Color(.systemBackground)
            if look.back.count > 1 { LinearGradient(colors: look.back.map { Color(argb: $0) }, startPoint: .top, endPoint: .bottom) }
            else if let one = look.back.first { Color(argb: one) }
            if let picture = looks.pictures[look.picture] {
                GeometryReader { space in Image(uiImage: picture).resizable().scaledToFill().frame(width: space.size.width, height: space.size.height).clipped() }
            }
            if !look.photo.isEmpty, let photo = looks.photo, photo.name == look.photo {
                GeometryReader { space in Image(uiImage: photo.image).resizable().scaledToFill().frame(width: space.size.width, height: space.size.height).clipped() }
                Color.black.opacity(0.38)
            }
        }
        .animation(still ? nil : .easeInOut(duration: 0.2), value: look)
        .ignoresSafeArea(edges: preview ? [] : .all)
        .task(id: look.photo) { await looks.showPhoto(look.photo) }
        .task(id: ThemePictureKey(address: look.picture, load: loadKey)) {
            if loadKey.active { await looks.want(look.picture, theme: look.theme) }
        }
        .accessibilityHidden(true)
    }
}

/// In place of the composer in a request or spam chat.
struct RequestBar: View {
    @EnvironmentObject private var model: Model
    let spot: Spot, info: Info
    @Binding var ask: Question?

    var body: some View {
        ViewThatFits(in: .vertical) {
            request.fixedSize(horizontal: false, vertical: true)
            ScrollView { request }.frame(maxHeight: 240)
        }
        .background(.bar)
    }

    private var request: some View {
        VStack(spacing: 6) {
            Text("If you reply, \(info.who) will also be able to see info like your Active Status and when you’ve read messages.")
                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            PigeonLine {
                if info.block {
                    Button(role: .destructive) { ask = Question(title: "Block \(info.who)?", text: "They are blocked on your account, on all your devices.", button: "Block", danger: true) {
                        await model.change("block", ["block": true], in: spot.id, done: "Blocked") } } label: { action("Block") }
                }
                if info.delete {
                    Button(role: .destructive) { ask = Question(title: "Delete this chat?", text: "It cannot be undone. Other people keep their copy.", button: "Delete", danger: true) {
                        await model.delete(spot.id, encrypted: spot.encrypted) } } label: { action("Delete") }
                }
                if info.accept {
                    Button { Task { await model.change("accept", in: spot.id, done: "Accepted") } } label: { action("Accept").bold() }
                }
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 8)
        .frame(maxWidth: 580).frame(maxWidth: .infinity)
    }

    private func action(_ title: String) -> some View {
        Text(title).frame(maxWidth: .infinity, minHeight: 44).contentShape(Rectangle())
    }
}
