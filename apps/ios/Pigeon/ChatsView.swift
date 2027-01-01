import SwiftUI

/// Which screen a step of the way is.
struct PageView: View {
    let page: Page

    var body: some View {
        switch page {
        case .chat(let spot): ChatView(spot: spot).id(spot)
        case .details(let spot): DetailsView(spot: spot)
        case .media(let spot): SharedMedia(spot: spot)
        case .pins(let spot): PinsView(spot: spot)
        case .members(let spot): MembersView(spot: spot)
        case .search(let spot, let query): ChatSearch(spot: spot, query: query)
        case .list(let list): FolderView(list: list)
        case .settings: SettingsView()
        case .restore: RestoreView()
        case .people(let list): PeopleListView(list: list)
        case .keys(let spot): KeysView(spot: spot)
        case .person(let id, let name): PersonView(id: id, name: name)
        }
    }
}

struct ChatsView: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @State private var query = ""
    @State private var writing = false
    @State private var queued: PendingActionsViewScope?

    var body: some View {
        ChatList(query: $query)
            .navigationTitle("Chats")
            .searchable(text: $query, prompt: "Search")
            .autocorrectionDisabled()
            .toolbar {
                ToolbarItemGroup(placement: .navigationBarTrailing) {
                    if !outbox.pendingActions.isEmpty {
                        Button { queued = PendingActionsViewScope(generation: model.accountGeneration, context: outbox.fileContext) } label: {
                            HStack(spacing: 4) {
                                Image(systemName: "clock.arrow.circlepath")
                                Text("\(outbox.pendingActions.count)").font(.caption.monospacedDigit())
                            }
                        }
                        .accessibilityLabel("Queued actions, \(outbox.pendingActions.count) waiting")
                        .accessibilityHint("See and cancel queued actions across all chats.")
                        .accessibilityIdentifier("pending-actions-open")
                    }
                    Button { writing = true } label: { Image(systemName: "square.and.pencil") }.accessibilityLabel("New message")
                }
            }
            .sheet(isPresented: $writing) { NewMessage() }
            .sheet(item: $queued) { PendingActionsView(scope: $0) }
            .onChange(of: model.online) { if $0 { Notices.ask() } }
    }
}

private struct ChatList: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @Environment(\.isSearching) private var searching
    @Binding var query: String
    @AppStorage("stories") private var stories = false
    @State private var storyRefresh = 0
    @State private var unreadOnly = false

    private var active: [Chat] { model.chats.filter { !$0.group && model.isActive($0.id) } }

    var body: some View {
        List {
            if searching || !query.isEmpty { SearchResults(query: $query) } else {
                if let notice = model.notice { Text(notice).font(.footnote).foregroundStyle(.secondary).frame(maxWidth: .infinity).listRowSeparator(.hidden) }
                if stories && !unreadOnly { StoryTray(refresh: storyRefresh) }
                if !active.isEmpty && !unreadOnly { activeRow }
                filter
                if unreadOnly {
                    ChatPages(list: .unread, empty: "No unread chats") { ChatLink(chat: $0, list: .chats) }
                } else {
                    ForEach(model.chats) { chat in
                        ChatLink(chat: chat, list: .chats).task { await model.moreChats(after: chat) }
                    }
                }
            }
        }
        .listStyle(.plain)
        .refreshable { await model.hurry(); storyRefresh += 1 }
        .overlay {
            if !searching && query.isEmpty {
                if !model.loaded { ProgressView() }
                else if !unreadOnly && model.chats.isEmpty && !stories { Nothing() }
            }
        }
    }

    private var filter: some View {
        HStack {
            ForEach([false, true], id: \.self) { only in
                Button(only ? "Unread" : "All") { unreadOnly = only }
                    .font(.subheadline.weight(.medium)).buttonStyle(.bordered).buttonBorderShape(.capsule)
                    .tint(unreadOnly == only ? Color.pigeon : .secondary).accessibilityAddTraits(unreadOnly == only ? .isSelected : [])
            }
        }
        .listRowSeparator(.hidden)
    }

    private var activeRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(alignment: .top, spacing: 16) {
                ForEach(active) { chat in
                    Button { model.way.append(.chat(chat.spot)) } label: {
                        VStack(spacing: 4) {
                            Face(chat: chat.id, name: chat.name, size: 58, dot: true)
                            Text(chat.name.split(separator: " ").first.map(String.init) ?? "").font(.caption).lineLimit(1).frame(width: 64)
                        }
                    }
                    .buttonStyle(.plain).accessibilityLabel("\(chat.name), active now")
                }
            }
            .padding(.vertical, 4)
        }
        .listRowSeparator(.hidden)
    }
}

/// An empty list right after signing in is one whose chats are still on their way.
private struct Nothing: View {
    @EnvironmentObject private var model: Model
    @State private var waited = false

    var body: some View {
        VStack(spacing: 12) {
            if !waited { ProgressView() }
            Text(waited ? model.online ? "No chats yet" : "Your chats appear here once connected." : "Loading your chats…").foregroundStyle(.secondary)
        }
        .task(id: model.online) {
            waited = false
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            if !Task.isCancelled { waited = true }
        }
    }
}

/// A chat in a list, with what one can do to it without opening it.
struct ChatLink: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    let chat: Chat, list: Lists
    @State private var asked: Question?

    @State private var previewing = false

    private var muted: Bool { chat.muted || keep.muted(chat.id) }

    var body: some View {
        Button { model.way.append(.chat(chat.listSpot)) } label: { ChatRow(chat: chat) }
            .accessibilityIdentifier("chat-link-" + chat.id)
            .asking($asked)
            .swipeActions(edge: .leading) {
                if list != .requests && list != .spam { read.tint(Color.pigeon) }
                if list == .chats { pin.tint(.orange) }
            }
            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                Button(action: delete) { Label("Delete", systemImage: "trash") }.tint(.red)
                if list == .chats || list == .archived { archive.tint(.purple) }
                if list == .chats { Button { Task { await model.mute(chat.id, minutes: muted ? 0 : nil) } } label: { Label(muted ? "Unmute" : "Mute", systemImage: muted ? "bell" : "bell.slash") }.tint(.gray) }
            }
            .contextMenu {
                Button { model.way.append(.chat(chat.listSpot)) } label: { Label("Open chat", systemImage: "bubble.left") }
                Button { previewing = true } label: { Label("Preview messages", systemImage: "eye") }
                if list != .requests && list != .spam { read }
                if list == .chats { pin }
                if muted { Button { Task { await model.mute(chat.id, minutes: 0) } } label: { Label("Unmute", systemImage: "bell") } }
                else if list == .chats {
                    Menu {
                        ForEach([(15, "For 15 minutes"), (60, "For 1 hour"), (480, "For 8 hours"), (1440, "For 24 hours")], id: \.0) { minutes, name in Button(name) { Task { await model.mute(chat.id, minutes: minutes) } } }
                        Button("Until I turn it back on") { Task { await model.mute(chat.id, minutes: nil) } }
                    } label: { Label("Mute", systemImage: "bell.slash") }
                }
                if list == .chats || list == .archived { archive }
                Button { model.way += [.chat(chat.spot), .details(chat.spot)] } label: { Label("Chat info", systemImage: "info.circle") }
                Button(role: .destructive, action: delete) { Label("Delete", systemImage: "trash") }
            } preview: {
                ChatPreviewView(spot: chat.spot, account: model.account, inbox: model.inbox)
                    .environmentObject(model)
            }
            // Native menu previews are snapshots on some iOS versions. Offer the same
            // saved-only content in a scrollable sheet for VoiceOver and larger text.
            .sheet(isPresented: $previewing) {
                ChatPreviewSheet(spot: chat.spot, account: model.account, inbox: model.inbox)
            }
    }

    private var read: some View {
        Button { Task { if chat.unread { await model.markRead(chat) } else { await model.markUnread(chat) } } } label: {
            Label(chat.unread ? "Mark as read" : "Mark as unread", systemImage: chat.unread ? "envelope.open" : "envelope.badge")
        }
    }

    private var pin: some View {
        Button { Task { await model.pin(chat.id, !chat.pinned) } } label: { Label(chat.pinned ? "Unpin" : "Pin", systemImage: chat.pinned ? "pin.slash" : "pin") }
    }

    private var archive: some View {
        let away = list != .archived
        return Button { Task { await model.change("archive", ["archive": away], in: chat.id, done: away ? "Chat archived" : "Chat unarchived") } } label: {
            Label(away ? "Archive" : "Unarchive", systemImage: away ? "archivebox" : "tray.and.arrow.up")
        }
    }

    private func delete() {
        Task {
            guard let info = await model.info(chat.id), info.delete else { Toast.say("This chat can’t be deleted here."); return }
            asked = DetailsView.delete(chat.spot, model)
        }
    }
}

private struct ChatRow: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    let chat: Chat

    var body: some View {
        HStack(spacing: 12) {
            Face(chat: chat.id, name: chat.name, size: 56, dot: true)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 4) {
                    Text(chat.name).font(chat.unread ? .body.bold() : .body).foregroundStyle(Color.primary).lineLimit(1)
                    if chat.muted || keep.muted(chat.id) { Image(systemName: "bell.slash.fill").font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Muted") }
                    if chat.pinned { Image(systemName: "pin.fill").font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Pinned") }
                }
                HStack(spacing: 0) {
                    line.lineLimit(1).layoutPriority(0)
                    Text(" · " + Words.when(chat.at)).foregroundStyle(.secondary).lineLimit(1).layoutPriority(1)
                }
                .font(.subheadline.weight(chat.unread ? .semibold : .regular))
            }
            Spacer(minLength: 0)
            if chat.unread { Circle().fill(Color.pigeon).frame(width: 11, height: 11).accessibilityLabel("Unread") }
            else if chat.own && chat.seen { Image(systemName: "eye.fill").font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Seen") }
            else if chat.own { Image(systemName: chat.delivered ? "checkmark.circle.fill" : "checkmark.circle").font(.caption).foregroundStyle(.secondary).accessibilityLabel(chat.delivered ? "Delivered" : "Sent") }
        }
        .padding(.vertical, 3).contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    private var line: Text {
        if let names = model.typing[chat.id] {
            let who = names.first { !$0.isEmpty }.flatMap { $0.split(separator: " ").first.map(String.init) }
            return Text(chat.group && who != nil ? "\(who!) is typing…" : "Typing…").foregroundColor(.pigeon)
        }
        if let draft = keep.draft(chat.id), !draft.text.isEmpty { return Text("Draft: ").foregroundColor(.red) + Text(draft.text.replacingOccurrences(of: "\n", with: " ")).foregroundColor(.secondary) }
        return Text(chat.line.isEmpty ? "No messages yet" : chat.line.replacingOccurrences(of: "\n", with: " ")).foregroundColor(chat.unread ? .primary : .secondary)
    }
}

/// Requests, spam or the archive.
struct FolderView: View {
    @EnvironmentObject private var model: Model
    let list: Lists

    private var title: String { list == .requests ? "Message requests" : list == .spam ? "Spam" : "Archive" }

    var body: some View {
        List {
            if list == .requests {
                Text("Open a chat to get more info about who’s messaging you. They won’t know that you’ve seen it until you accept.").font(.footnote).foregroundStyle(.secondary).listRowSeparator(.hidden)
            }
            ChatPages(list: list, empty: list == .requests ? "No message requests" : list == .spam ? "No spam" : "No archived chats") {
                ChatLink(chat: $0, list: list)
            }
        }
        .listStyle(.plain)
        .navigationTitle(title).navigationBarTitleDisplayMode(.inline)
    }
}

struct MenuView: View {
    @EnvironmentObject private var model: Model
    @State private var code = false
    @State private var accounts = false

    /// The account's own address. Only a name with a letter in it is one.
    private var link: String { "https://m.me/" + (model.username.flatMap { $0.contains(where: \.isLetter) ? $0 : nil } ?? model.account ?? "") }

    var body: some View {
        List {
            Section {
                HStack(spacing: 14) {
                    Face(person: model.account ?? "", name: model.name.isEmpty ? "Me" : model.name, size: 60)
                    Text(model.name.isEmpty ? "You" : model.name).font(.title3.bold())
                    Spacer()
                    Button { code = true } label: { Image(systemName: "qrcode").font(.title3) }.accessibilityLabel("Your QR code")
                }
                .padding(.vertical, 4)
            }
            Section {
                NavigationLink(value: Page.list(.requests)) { Label("Message requests", systemImage: "ellipsis.bubble").badge(model.requests) }
                NavigationLink(value: Page.list(.archived)) { Label("Archive", systemImage: "archivebox") }
                NavigationLink(value: Page.list(.spam)) { Label("Spam", systemImage: "xmark.bin") }
            }
            Section {
                Button { accounts = true } label: { Label("Switch account", systemImage: "person.2") }
                NavigationLink(value: Page.settings) { Label("Settings", systemImage: "gearshape") }
            }
        }
        .navigationTitle("Menu")
        .sheet(isPresented: $code) { CodeView(title: model.name, link: link) }
        .sheet(isPresented: $accounts) { AccountView() }
    }
}
