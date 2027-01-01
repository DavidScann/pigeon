import CoreImage.CIFilterBuiltins
import PhotosUI
import SwiftUI

/// Everything about one chat, and what can be changed in it.
struct DetailsView: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @EnvironmentObject private var looks: Looks
    @Environment(\.dynamicTypeSize) private var textSize
    let spot: Spot
    @State private var info: Info?
    @State private var look: Row = [:]
    @State private var currentTheme: Int?
    @State private var asked: Question?
    @State private var sheet: Part?
    @State private var muting = false
    @State private var naming = false
    @State private var name = ""
    @State private var photo: PhotosPickerItem?
    @State private var choosing = false

    enum Part: String, Identifiable { case theme, emoji, nicknames, code, group, timer, forward; var id: String { rawValue } }

    private var title: String { info?.title ?? spot.name }
    private var muted: Bool { info?.muted == true || keep.muted(spot.id) }
    private var emoji: String { keep.saved.emoji?[spot.id] ?? look.words("emoji") ?? "👍" }
    private var pinned: Bool { model.chats.first { $0.id == spot.id }?.pinned ?? false }
    private var canCall: Bool {
        guard let info else { return false }
        return (info.single || info.plainGroup || info.sealedGroup) && !info.held && !info.blocked && !info.restricted
    }

    var body: some View {
        List {
            Section { head }
                .pigeonPhotoRow(vertical: 8)
                .listRowBackground(Color.clear).listRowSeparator(.hidden)
            Section {
                Toggle(isOn: Binding { keep.mentionsWhenMuted(spot.id) } set: { on in
                    keep.mentionsWhenMuted(spot.id, on)
                    Notices.muteChanged()
                }) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Mentions and replies")
                        Text("Notify you when someone mentions you or replies to you, even when this chat is muted. Off by default.")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
                .accessibilityIdentifier("chat.mentionsWhenMuted")
                .disabled(model.account == nil || model.accountBusy)
            } header: { Text("Notifications on this device") }
            if let info {
                customization(info)
                about(info)
                support(info)
            }
        }
        .pigeonGroups()
        .navigationTitle("").navigationBarTitleDisplayMode(.inline)
        .task(id: [model.revision, looks.revision]) {
            if let row = try? await model.ask("info", in: spot.id) {
                (info, look) = (Info(row), row.row("look") ?? [:])
                currentTheme = model.serverTheme(look["theme"] as? Int, in: spot.id)
            }
        }
        .asking($asked)
        .sheet(isPresented: $muting) { ChatMutePicker(spot: spot) }
        .alert("Edit group name", isPresented: $naming) {
            TextField("Group name", text: $name)
            Button("Cancel", role: .cancel) {}
            Button("Save") {
                let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
                if !name.isEmpty && name != info?.name { Task { await model.change("rename", ["name": name], in: spot.id, done: "Group renamed") } }
            }
        }
        .photosPicker(isPresented: $choosing, selection: $photo, matching: .images)
        .onChange(of: photo) { item in if let item { photo = nil; Task { await setPhoto(item) } } }
        .sheet(item: $sheet) { part in
            switch part {
            case .theme: ThemePicker(spot: spot, everyone: info?.theme == true, current: currentTheme)
            case .emoji: QuickEmoji(spot: spot, everyone: info?.emoji == true, current: emoji).presentationDetents([.medium, .large])
            case .nicknames: Nicknames(spot: spot)
            case .code: CodeView(title: title, link: info?.invite ?? "")
            case .group: PeoplePicker(title: "New group", button: "Create", chosen: info.flatMap { info in info.members.first { $0.id == info.peer }.map { Person(["id": $0.id, "name": $0.shown]) } }.map { [$0] } ?? []) { await Groups.create(model, $0) }
            case .timer: TimerPicker(spot: spot, now: info?.timer ?? -1).presentationDetents([.medium, .large])
            case .forward: Forward(message: nil, files: [], text: info?.invite)
            }
        }
    }

    private var head: some View {
        VStack(spacing: 6) {
            Face(chat: spot.id, name: title, size: 72, dot: true)
            Text(title).font(.title2.bold()).multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if spot.encrypted { Label("End-to-end encrypted", systemImage: "lock.fill").font(.footnote).foregroundStyle(.secondary) }
            if let line = ChatMuteScope.summary(device: keep.muted(spot.id), account: info?.muted == true) {
                Text(line).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(minimum: 44), spacing: 12),
                                    count: canCall && !textSize.isAccessibilitySize ? 4 : 2), spacing: 12) {
                if canCall, let info {
                    round("Audio", "phone.fill") { asked = .call(model: model, spot: spot, info: info, video: false, name: title) }
                    round("Video", "video.fill") { asked = .call(model: model, spot: spot, info: info, video: true, name: title) }
                }
                round(muted ? "Unmute" : "Mute", muted ? "bell.slash.fill" : "bell.fill") { muting = true }
                round("Search", "magnifyingglass") { model.path.append(.search(spot)) }
            }
            .frame(maxWidth: canCall ? 320 : 240)
            .padding(.top, 6)
        }
        .frame(maxWidth: .infinity)
    }

    private func round(_ name: String, _ icon: String, _ act: @escaping () -> Void) -> some View { Button(action: act) { circle(name, icon) }.buttonStyle(.plain) }

    private func circle(_ name: String, _ icon: String) -> some View {
        VStack(spacing: 4) {
            Image(systemName: icon).font(.system(size: 17, weight: .semibold)).frame(width: 44, height: 44).background(Color(.secondarySystemFill), in: Circle())
                .accessibilityHidden(true)
            Text(name).font(.caption).fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, minHeight: 44)
        .contentShape(Rectangle()).accessibilityElement(children: .combine)
    }

    private func customization(_ info: Info) -> some View {
        Section("Customization") {
            row("Theme", "paintpalette.fill", note: themeName) { sheet = .theme }
            Button { sheet = .emoji } label: { HStack { Label("Quick reaction", systemImage: "hand.thumbsup.fill"); Spacer(); Text(emoji) } }.tint(.primary)
            if info.nicknames || info.manageGroup { row("Nicknames", "textformat") { sheet = .nicknames } }
        }
    }

    private var themeName: String {
        if keep.saved.photos?[spot.id] != nil { return "Photo" }
        if let color = keep.saved.colors?[spot.id] { return Look.colors.first { $0.0 == color }?.1 ?? "Custom color" }
        let id = keep.saved.themes?[spot.id] ?? currentTheme ?? 0
        return looks.theme(id)?.label ?? (id > 0 ? "Chat theme" : "Default")
    }

    private func about(_ info: Info) -> some View {
        Section("Chat info") {
            if info.single, !info.peer.isEmpty, !info.held { NavigationLink(value: Page.person(info.peer, title)) { Label("Profile", systemImage: "person.crop.circle") } }
            if info.single, !info.peer.isEmpty, !info.held, !info.blocked { row("Create group chat with \(title)", "person.2.badge.plus") { sheet = .group } }
            if info.manageGroup {
                NavigationLink(value: Page.members(spot)) { HStack { Label("Members", systemImage: "person.2.fill"); Spacer(); Text("\(info.members.count)").foregroundStyle(.secondary) } }
                row("Edit group name", "pencil") { name = info.name; naming = true }
                row("Change group photo", "photo") { choosing = true }
            }
            if info.changeApproval {
                Toggle(isOn: Binding { info.approval == true } set: { on in
                    asked = Question(title: on ? "Require approval to join?" : "Stop requiring approval?",
                        text: on ? "New people need to be approved by group admins before they join." : "New people can join this group without an admin approving them.",
                        button: on ? "Require approval" : "Turn off") { await model.change("approval", ["on": on], in: spot.id, done: "Done") }
                }) { Label("Admin approval", systemImage: "person.badge.shield.checkmark") }
            }
            if info.plainGroup && !info.held && !info.invite.isEmpty {
                row("Copy invite link", "link") { UIPasteboard.general.string = info.invite; Toast.say("Invite link copied") }
                row("Share link", "square.and.arrow.up") { Saving.share([info.invite]) }
                row("QR code", "qrcode") { sheet = .code }
                if info.admin {
                    row("Reset link", "arrow.counterclockwise") {
                        asked = Question(title: "Reset invite link?", text: "The current link will stop working. People who already joined stay in the group.", button: "Reset") {
                            await model.change("reset_invite", in: spot.id, done: "Invite link reset") }
                    }
                }
            }
            NavigationLink(value: Page.media(spot)) { Label("View media, files & links", systemImage: "photo.on.rectangle") }
            if !info.held { NavigationLink(value: Page.pins(spot)) { Label("Pinned messages", systemImage: "pin.fill") } }
        }
    }

    private func support(_ info: Info) -> some View {
        Section("Privacy & support") {
            if info.encrypted && !info.held { NavigationLink(value: Page.keys(spot)) { Label("Verify end-to-end encryption", systemImage: "key.fill") } }
            if info.receipts {
                Toggle(isOn: Binding { !info.receiptsOff && model.activitySharing } set: { on in
                    Task { _ = try? await model.ask("receipts", ["off": !on], in: spot.id); await model.reload() }
                }) { Label("Read receipts", systemImage: "eye.fill") }
                    .disabled(!model.activitySharing)
            }
            if info.timed { row("Disappearing messages", "timer", note: ChatExpiry(info.timer).label) { sheet = .timer } }
            if info.pinnable { row(pinned ? "Unpin" : "Pin", pinned ? "pin.slash" : "pin") { Task { await model.pin(spot.id, !pinned) } } }
            if info.accept { row("Accept request", "checkmark.circle") { Task { await model.change("accept", in: spot.id, done: "Accepted") } } }
            if info.archive { row("Archive", "archivebox") { Task { if await model.change("archive", ["archive": true], in: spot.id, done: "Chat archived") { model.leaveChat() } } } }
            if info.unarchive { row("Unarchive", "archivebox") { Task { await model.change("archive", ["archive": false], in: spot.id, done: "Chat unarchived") } } }
            if info.restrict {
                row("Restrict", "person.crop.circle.badge.minus") {
                    asked = Question(title: "Restrict \(info.who)?", text: "Your chat with them will be removed from your inbox and you won’t receive notifications if they message you. We won’t tell them you restricted them.", button: "Restrict") {
                        await model.change("restrict", ["restrict": true], in: spot.id, done: "You restricted \(info.who)") }
                }
            }
            if info.unrestrict { row("Unrestrict", "person.crop.circle.badge.checkmark") { Task { await model.change("restrict", ["restrict": false], in: spot.id, done: "Unrestricted") } } }
            if info.block {
                row("Block", "hand.raised.fill") {
                    asked = Question(title: "Block \(info.who)?", text: "They are blocked on your account, on all your devices. You cannot reply to them until you unblock them.", button: "Block", danger: true) {
                        await model.change("block", ["block": true], in: spot.id, done: "Blocked") }
                }
            }
            if info.unblock { row("Unblock", "hand.raised.slash") { Task { await model.change("block", ["block": false], in: spot.id, done: "Unblocked") } } }
            if info.leave {
                row("Leave group", "rectangle.portrait.and.arrow.right", red: true) {
                    asked = Question(title: "Leave this group?", text: "Everyone in it can see that you left. You cannot return unless someone in the group adds you.", button: "Leave", danger: true) {
                        if await model.change("leave", in: spot.id, done: "You left the group") { model.leaveChat() } }
                }
            }
            if info.delete { row("Delete chat", "trash", red: true) { asked = Self.delete(spot, model) } }
        }
    }

    static func delete(_ spot: Spot, _ model: Model) -> Question {
        Question(title: "Delete chat?", text: spot.encrypted ? "“\(spot.name)” and its messages will be removed from this device and your other devices. Other people keep their copy. You can’t undo this."
            : "This removes the chat and its history from your account on all your devices. It cannot be undone. Other people keep their copy.", button: "Delete", danger: true) {
            await model.delete(spot.id, encrypted: spot.encrypted)
        }
    }

    private func row(_ name: String, _ icon: String, note: String = "", red: Bool = false, _ act: @escaping () -> Void) -> some View {
        Button(role: red ? .destructive : nil, action: act) {
            LabeledContent {
                if !note.isEmpty { Text(note).foregroundStyle(.secondary) }
            } label: { Label(name, systemImage: icon).fixedSize(horizontal: false, vertical: true) }
        }
        .tint(red ? .red : .primary)
    }

    private func setPhoto(_ item: PhotosPickerItem) async {
        guard let data = try? await item.loadTransferable(type: Data.self), let image = await Pictures.load(data, edge: 1024), let jpeg = image.jpegData(compressionQuality: 0.88) else { Toast.say("This photo can’t be read."); return }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".jpg")
        guard (try? jpeg.write(to: file)) != nil else { return }
        asked = Question(title: "Change the group photo?", text: "Everyone in this group will see this picture. It is uploaded without end-to-end encryption.", button: "Change photo") {
            await model.change("photo", ["path": file.path], in: spot.id, done: "Photo changed")
            try? FileManager.default.removeItem(at: file)
        }
    }
}

/// Colors, themes and a photo for a chat. Themes are for everyone in it or for this device, the others for this device.
struct ThemePicker: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @EnvironmentObject private var looks: Looks
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var scene
    @Environment(\.dynamicTypeSize) private var textSize
    let spot: Spot, everyone: Bool, current: Int?
    @State private var chosen: Looks.Theme?
    @State private var photo: PhotosPickerItem?
    @State private var taking = false

    private var color: Int? { keep.saved.colors?[spot.id] }
    private var worn: Int? { color == nil ? keep.saved.themes?[spot.id] ?? current : nil }
    private var behind: String? { keep.saved.photos?[spot.id] }
    private var loadKey: ThemeLoadKey {
        ThemeLoadKey(id: worn, revision: looks.revision, session: model.session, online: model.online,
                     sparing: model.sparing, active: scene == .active && !model.hidden)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Preview a theme, then choose who sees it. Colors and photos stay on this device.")
                        .font(.subheadline).foregroundStyle(.secondary)
                    heading("On this device only")
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 16) { photoControls }.fixedSize(horizontal: true, vertical: false)
                        VStack(alignment: .leading, spacing: 4) { photoControls }
                    }
                    .disabled(taking)
                    grid {
                        ForEach(Look.colors, id: \.0) { value, name in
                            choice(Look(color: value), name, id: "color.\(value)", on: value == color) { keep.dress(spot.id, color: value); dismiss() }
                        }
                    }
                    if !looks.unlisted.isEmpty {
                        heading("Custom themes on this device")
                        grid {
                            ForEach(looks.unlisted) { theme in
                                choice(Look(theme, dark: scheme == .dark), theme.label, id: String(theme.id), on: theme.id == worn) { chosen = theme }
                            }
                        }
                    }
                    heading("Themes")
                    if let worn, let issue = looks.themeIssues[worn] {
                        Text(issue).font(.footnote).foregroundStyle(.secondary)
                        Button { Task { await looks.load(needing: worn, retry: true) } } label: {
                            Text("Retry chat theme").frame(minHeight: 44)
                        }.disabled(!model.online || looks.reading)
                    }
                    grid {
                        ForEach(looks.themes) { theme in
                            // Individually resolved themes may have newer artwork than the saved list.
                            let shown = looks.theme(theme.id) ?? theme
                            choice(Look(shown, dark: scheme == .dark), shown.label, id: String(theme.id), on: theme.id == worn) { chosen = shown }
                        }
                    }
                    if looks.reading { ProgressView("Loading themes…").frame(maxWidth: .infinity) }
                    if let issue = looks.issue {
                        Text(issue).font(.footnote).foregroundStyle(.secondary)
                    } else if looks.themes.isEmpty && !looks.reading {
                        Text("No themes are available yet. Refresh to try again.").font(.footnote).foregroundStyle(.secondary)
                    }
                    Button { Task { await looks.load(needing: worn, choosing: true, retry: true) } } label: {
                        Text(looks.themes.isEmpty ? "Load themes" : "Refresh themes").frame(minHeight: 44)
                    }
                    .disabled(looks.reading || !model.online).accessibilityIdentifier("theme.retry")
                }
                .frame(maxWidth: 640, alignment: .leading)
                .padding(.horizontal, 16).padding(.vertical, 12)
                .frame(maxWidth: .infinity)
            }
            .accessibilityIdentifier("theme.catalog")
            .refreshable { await looks.load(needing: worn, choosing: true, retry: true) }
            .navigationTitle("Theme").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                if keep.dressed(spot.id) { ToolbarItem(placement: .cancellationAction) { Button("Reset") { reset() }.accessibilityIdentifier("theme.reset") } }
            }
            .sheet(item: $chosen) { theme in
                ThemePreviewSheet(theme: theme, title: spot.name, everyone: everyone && looks.themes.contains { $0.id == theme.id },
                                  deviceOverride: keep.dressed(spot.id)) { shared in
                    if shared {
                        guard await model.change("theme", ["theme": theme.id], in: spot.id, done: "Theme changed") else { return false }
                    } else {
                        // A full theme replaces this device's photo and color. A shared change preserves them.
                        removePhoto()
                        keep.dress(spot.id, theme: theme.id)
                    }
                    chosen = nil
                    dismiss()
                    return true
                }
            }
            .onChange(of: photo) { item in if let item { photo = nil; Task { await take(item) } } }
        }
        .task(id: loadKey) { if loadKey.active { await looks.load(needing: worn, choosing: true) } }
    }

    private func heading(_ words: String) -> some View { Text(words).font(.headline).accessibilityAddTraits(.isHeader) }

    @ViewBuilder private var photoControls: some View {
        PhotosPicker(selection: $photo, matching: .images) {
            Label(behind == nil ? "Choose a photo" : "Change photo", systemImage: "photo")
                .fixedSize(horizontal: false, vertical: true).frame(minHeight: 44)
        }
        if behind != nil {
            Button(role: .destructive) { removePhoto() } label: {
                Text("Remove photo").fixedSize(horizontal: false, vertical: true).frame(minHeight: 44)
            }
        }
        if taking { ProgressView() }
    }

    private func grid<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: textSize.isAccessibilitySize ? 132 : 84), spacing: 12)], spacing: 12, content: content)
    }

    private func choice(_ look: Look, _ name: String, id: String, on: Bool, act: @escaping () -> Void) -> some View {
        Button(action: act) {
            VStack(spacing: 6) {
                ZStack {
                    if look.plain { Color(.secondarySystemFill) } else { Backdrop(look: look, preview: true) }
                    VStack(alignment: .trailing, spacing: 5) {
                        Capsule().fill(look.other.map { Color(argb: $0.colors[0]) } ?? Color.incoming).frame(width: 40, height: 14).frame(maxWidth: .infinity, alignment: .leading)
                        Capsule().fill(LinearGradient(colors: look.own.colors.map { Color(argb: $0) }, startPoint: .top, endPoint: .bottom)).frame(width: 48, height: 14)
                    }
                    .padding(10)
                }
                .frame(height: 80).clipShape(RoundedRectangle(cornerRadius: 14))
                .overlay { if on { RoundedRectangle(cornerRadius: 14).strokeBorder(Color.pigeon, lineWidth: 3) } }
                Text(name).font(.caption).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            }
        }
        .buttonStyle(.plain).accessibilityLabel(name).accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("theme.choice.\(id)")
    }

    private func take(_ item: PhotosPickerItem) async {
        taking = true
        defer { taking = false }
        guard let data = try? await item.loadTransferable(type: Data.self), let name = await looks.keepPhoto(data) else { Toast.say("This photo can’t be read."); return }
        removePhoto()
        keep.setPhoto(name, spot.id)
        dismiss()
    }

    private func removePhoto() {
        guard let behind else { return }
        keep.setPhoto(nil, spot.id)
        looks.dropPhoto(behind)
    }

    private func reset() { removePhoto(); keep.dress(spot.id) }
}

struct QuickEmoji: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var textSize
    @ScaledMetric(relativeTo: .title2) private var emojiSize: CGFloat = 28
    let spot: Spot, everyone: Bool
    @State var current: String
    @State private var other = false

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                Text("Quick reaction").font(.headline).accessibilityAddTraits(.isHeader)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: max(44, emojiSize + 12)), spacing: 8)], spacing: 8) {
                    ForEach(["👍", "❤️", "😆", "😮", "😢", "😡", "🔥", "🎉", "🙏", "😍", "👀", "💯", "✨", "🥰", "😎", "🤝", "🐦"], id: \.self) { emoji in
                        Button { current = emoji } label: {
                            Text(emoji).font(.system(size: emojiSize))
                                .frame(width: max(44, emojiSize + 12), height: max(44, emojiSize + 12))
                                .background(emoji == current ? Color.pigeon.opacity(0.25) : .clear, in: Circle())
                        }
                        .accessibilityAddTraits(emoji == current ? .isSelected : [])
                    }
                    Button { other = true } label: {
                        Image(systemName: "plus").font(.title3)
                            .frame(width: max(44, emojiSize + 12), height: max(44, emojiSize + 12))
                            .background(Color(.secondarySystemFill), in: Circle())
                    }.accessibilityLabel("Another emoji")
                }
                .buttonStyle(.plain)
                Text(current).font(.largeTitle)
                if everyone {
                    Button {
                        Task {
                            if await model.change("quick_emoji", ["emoji": current], in: spot.id, done: "Quick reaction changed") {
                                keep.setEmoji(nil, spot.id); dismiss()
                            }
                        }
                    } label: {
                        Text("For everyone in the chat").fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity)
                    }.buttonStyle(.borderedProminent)
                }
                Button { keep.setEmoji(current, spot.id); dismiss() } label: {
                    Text("This device only").fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity)
                }.buttonStyle(.bordered)
            }
            .controlSize(.large).buttonBorderShape(.capsule)
            .frame(maxWidth: 480).padding(.horizontal, 16).padding(.vertical, 12).frame(maxWidth: .infinity)
        }
        .tint(Color.pigeon).presentationDragIndicator(.visible)
        .sheet(isPresented: $other) {
            EmojiSheet(title: "Quick reaction") { current = $0 }
                .presentationDetents(textSize.isAccessibilitySize ? [.medium, .large] : [.height(140), .medium])
        }
    }
}

struct Nicknames: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    let spot: Spot
    @State private var info: Info?
    @State private var editing: Info.Member?
    @State private var name = ""

    var body: some View {
        NavigationStack {
            List(info?.members ?? []) { member in
                Button { name = member.nickname; editing = member } label: {
                    HStack {
                        Face(person: member.id, name: member.shown, size: 40)
                        VStack(alignment: .leading) { Text(member.shown); Text(member.nickname.isEmpty ? "Set nickname" : member.name).font(.caption).foregroundStyle(.secondary) }
                    }
                }
                .buttonStyle(.plain)
            }
            .pigeonGroups()
            .navigationTitle("Nicknames").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .alert(editing.map { $0.name.isEmpty ? $0.shown : $0.name } ?? "", isPresented: Binding { editing != nil } set: { if !$0 { editing = nil } }, presenting: editing) { member in
                TextField("Nickname", text: $name)
                Button("Cancel", role: .cancel) {}
                if !member.nickname.isEmpty { Button("Clear", role: .destructive) { save(member, "") } }
                Button("Set") { save(member, name.trimmingCharacters(in: .whitespacesAndNewlines)) }
            } message: { _ in Text("Everyone in this chat will see it.") }
        }
        .task(id: model.revision) { info = await model.info(spot.id) }
    }

    private func save(_ member: Info.Member, _ name: String) {
        guard name != member.nickname, let person = Int(member.id) else { return }
        Task { await model.change("nickname", ["person": person, "name": name], in: spot.id, done: name.isEmpty ? "Nickname cleared" : "Nickname set") }
    }
}

struct TimerPicker: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    let spot: Spot, now: Int
    private var current: ChatExpiry { ChatExpiry(now) }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    ForEach(current.choices) { option in
                        if let seconds = option.secondsToSend {
                            Button {
                                if option != current {
                                    Task { await outbox.act("timer", ["seconds": seconds], message: "", in: spot.id, failed: "Couldn’t change this.") }
                                }
                                dismiss()
                            } label: { choice(option) }.tint(.primary)
                                .disabled(option != current && !model.sendingAllowed)
                        } else {
                            choice(option).accessibilityAddTraits(.isSelected)
                        }
                    }
                } footer: {
                    Text("New messages disappear for everyone in the chat. People can still save or copy them before.")
                    if current.secondsToSend == nil {
                        Text("Your current setting is shown above. You can keep it, turn disappearing messages off, or change to 24 hours.")
                    }
                }
            }
            .pigeonGroups()
            .navigationTitle("Disappearing messages").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }

    private func choice(_ option: ChatExpiry) -> some View {
        HStack {
            Text(option.label)
            Spacer()
            if option == current { Image(systemName: "checkmark").accessibilityLabel("Current setting") }
        }
    }
}

struct CodeView: View {
    let title: String, link: String

    var body: some View {
        ScrollView {
            VStack(spacing: 16) {
                Text(title).font(.title3.bold()).accessibilityAddTraits(.isHeader)
                if let code {
                    Image(uiImage: code).interpolation(.none).resizable().scaledToFit()
                        .frame(maxWidth: 200).padding(12)
                        .background(.white, in: RoundedRectangle(cornerRadius: 16)).accessibilityLabel("QR code")
                }
                Text(link).font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Button { Saving.share([link]) } label: { Label("Share link", systemImage: "square.and.arrow.up") }
                    .buttonStyle(.bordered).controlSize(.large)
            }
            .multilineTextAlignment(.center).frame(maxWidth: 420).padding(16).frame(maxWidth: .infinity)
        }
        .presentationDetents([.medium, .large]).presentationDragIndicator(.visible)
    }

    private var code: UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(link.utf8)
        guard !link.isEmpty, let image = filter.outputImage, let cg = CIContext().createCGImage(image, from: image.extent) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// The people of a group.
struct MembersView: View {
    @EnvironmentObject private var model: Model
    let spot: Spot
    @State private var info: Info?
    @State private var adding = false
    @State private var asked: Question?

    var body: some View {
        List {
            if info?.manageGroup == true { Button { adding = true } label: { Label("Add people", systemImage: "person.badge.plus") } }
            ForEach((info?.members ?? []).sorted { ($0.admin ? 0 : 1, $0.shown) < ($1.admin ? 0 : 1, $1.shown) }) { member in
                HStack {
                    Face(person: member.id, name: member.shown, size: 42, dot: true)
                    VStack(alignment: .leading) {
                        Text(member.id == model.account ? "You" : member.shown)
                        if member.admin { Text("Admin").font(.caption).foregroundStyle(.secondary) }
                    }
                    Spacer()
                    if member.id != model.account { menu(member) }
                }
                .pigeonPhotoRow(vertical: 4)
            }
        }
        .pigeonGroups()
        .navigationTitle("Members").navigationBarTitleDisplayMode(.inline)
        .task(id: model.revision) { info = await model.info(spot.id) }
        .asking($asked)
        .sheet(isPresented: $adding) {
            PeoplePicker(title: "Add people", button: "Add", without: Set(info?.members.map(\.id) ?? [])) { people in
                switch await model.change("add_people", ["people": people.compactMap { Int($0.id) }], in: spot.id) {
                case .done: Toast.say("Added"); return true
                case .partial: Toast.say("Some of these people were not added. Check who is in the group."); return true
                default: return false
                }
            }
        }
    }

    private func menu(_ member: Info.Member) -> some View {
        let person = Int(member.id) ?? 0, who = member.shown
        return Menu {
            Button("Message") { Task { await Groups.message(model, member.id, who) } }
            Button("Profile") { model.path.append(.person(member.id, who)) }
            if info?.plainGroup == true && info?.admin == true {
                Button(member.admin ? "Remove as admin" : "Make admin") {
                    asked = Question(title: member.admin ? "Remove \(who) as admin?" : "Make \(who) an admin?", text: "Everyone in the group can see this.", button: member.admin ? "Remove admin" : "Make admin") {
                        await model.change("admin", ["person": person, "admin": !member.admin], in: spot.id, done: "Done") }
                }
            }
            if info?.manageGroup == true {
                Button("Remove from group", role: .destructive) {
                    asked = Question(title: "Remove \(who)?", text: "They stop receiving messages from this group, and the group can see that you removed them.", button: "Remove", danger: true) {
                        await model.change("remove_person", ["person": person], in: spot.id, done: "Removed") }
                }
            }
        } label: { Image(systemName: "ellipsis").frame(width: 44, height: 44).contentShape(Rectangle()) }.accessibilityLabel("Options for \(who)")
    }
}

enum Groups {
    @MainActor static func create(_ model: Model, _ people: [Person]) async -> Bool {
        guard people.count > 1 else { Toast.say("Choose at least two people."); return false }
        guard await model.change("new_group", ["people": people.compactMap { Int($0.id) }]) == .done else { return false }
        if let thread = (try? await model.ask("created_group", ["request": model.lastChange]))?.words("thread") {
            for _ in 0..<10 { if let spot = await model.spot(thread) { model.show(spot); return true }; try? await Task.sleep(nanoseconds: 500_000_000) }
        }
        Toast.say("Group created")
        return true
    }

    /// Opens the chat with someone, when there is one.
    @MainActor static func message(_ model: Model, _ person: String, _ name: String) async {
        let generation = model.accountGeneration
        guard !person.isEmpty, person != model.account else { return }
        let thread = (try? await model.ask("chat_with", ["person": person]))?.words("thread")
        guard model.isCurrentAccount(generation), !Task.isCancelled, !model.hidden else { return }
        if let thread { await model.show(thread: thread) }
        else { model.recipient = Person(["id": person, "name": name]) }
    }
}

/// What is saved about a person.
struct PersonView: View {
    @EnvironmentObject private var model: Model
    let id: String, name: String
    @State private var found: Row = [:]
    @State private var share = false

    var body: some View {
        List {
            Section {
                VStack(spacing: 6) {
                    Face(person: id, name: name, size: 72, dot: true)
                    Text(found.words("name") ?? name).font(.title2.bold())
                        .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                    if let active = model.active[id] { Text(Words.active(until: active.until, last: active.last)).font(.footnote).foregroundStyle(.secondary) }
                }
                .frame(maxWidth: .infinity)
            }
            .pigeonPhotoRow(vertical: 8)
            .listRowBackground(Color.clear).listRowSeparator(.hidden)
            Section {
                Button { Task { await Groups.message(model, id, name) } } label: { Label("Message", systemImage: "message.fill") }
                Button { if let url = URL(string: "https://www.facebook.com/\(id)") { UIApplication.shared.open(url) } } label: { Label("View Facebook profile", systemImage: "safari") }
            }
            .tint(.primary)
            let groups = found.rows("groups")
            if !groups.isEmpty {
                Section("Groups in common") {
                    ForEach(groups.map(Person.init)) { group in
                        Button { Task { await model.show(thread: group.id) } } label: { HStack { Face(chat: group.id, name: group.name, size: 36); Text(group.name) } }.tint(.primary)
                    }
                }
            }
        }
        .pigeonGroups()
        .navigationTitle("Profile").navigationBarTitleDisplayMode(.inline)
        .task { found = (try? await model.ask("person", ["person": id])) ?? [:] }
    }
}

/// The keys two people can compare to be sure that nobody is in between.
struct KeysView: View {
    @EnvironmentObject private var model: Model
    let spot: Spot
    @State private var own = ""
    @State private var others: [(person: String, name: String, key: String)] = []
    @State private var failed = false

    var body: some View {
        List {
            Section { key(own.isEmpty ? "This iPhone has no encryption key yet." : own) } header: { Text("Your key") } footer: { Text("You can compare keys to check messages and calls are secured with end-to-end encryption.") }
            ForEach(Array(others.enumerated()), id: \.offset) { _, one in Section(one.person == model.account ? "Your other device’s key" : "\(one.name)’s key") { key(one.key) } }
            if failed { Text("Couldn’t read the saved keys.").foregroundStyle(.secondary) } else if others.isEmpty { Text("No key is saved yet.").foregroundStyle(.secondary) }
        }
        .pigeonGroups()
        .navigationTitle("Compare keys").navigationBarTitleDisplayMode(.inline)
        .task {
            guard let secret = Vault.read(.chatKey), let info = await model.info(spot.id),
                  let found = try? await model.ask("keys", ["key": secret, "members": info.members.map(\.id)], in: spot.id) else { failed = true; return }
            own = found.text("own")
            others = found.rows("others").map { row in (person: row.text("person"), name: info.members.first { $0.id == row.text("person") }?.shown ?? "This person", key: row.text("key")) }
        }
    }

    private func key(_ text: String) -> some View { Text(text).font(.footnote.monospaced()).textSelection(.enabled) }
}
