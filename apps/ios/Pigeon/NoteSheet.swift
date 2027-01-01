import SwiftUI

/// StoryTray presents nil to write, or its NoteEntry to look at a note. The same opt-in used by
/// the tray is checked here as well, including while an asynchronous request is in flight.
@MainActor struct NoteSheet: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("stories") private var enabled = false
    @StateObject private var notes: NoteController
    @StateObject private var music = NoteSong(output: SongAudio())
    @State private var choosingMusic = false
    @State private var confirmDelete = false
    @State private var contentHeight: CGFloat = 360
    @ScaledMetric(relativeTo: .title3) private var editorHeight = 96.0
    @FocusState private var writing: Bool
    private let refresh: () -> Void

    let files: StoryFiles

    init(entry: NoteEntry?, files: StoryFiles, refresh: @escaping () -> Void) {
        self.refresh = refresh
        self.files = files
        let target = entry.map(NoteTarget.init)
        _notes = StateObject(wrappedValue: NoteController(target: target))
    }

    private var state: NoteState { notes.state }
    private var own: Bool { notes.target?.own(model.account) == true }
    private var detents: Set<PresentationDetent> {
        if typeSize.isAccessibilitySize || writing || contentHeight > 600 { return [.large] }
        return [.height(max(320, contentHeight + 64)), .large]
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if !enabled {
                        Label("Notes and stories are off", systemImage: "note.text")
                            .font(.headline)
                        Text("Turn on Notes and stories in Settings to use notes.")
                            .font(.subheadline).foregroundStyle(.secondary)
                    } else {
                        if !model.online { offline }
                        if !model.sendingAllowed {
                            Text("Turn on Allow sending in Settings to post, delete or reply to a note.")
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                        if state.composing { composer } else if let target = notes.target { viewer(target) }
                        if let message = state.message { result(message) }
                    }
                }
                .padding(20).frame(maxWidth: 560).frame(maxWidth: .infinity)
                .background {
                    GeometryReader { area in
                        Color.clear.preference(key: NoteSheetHeight.self, value: area.size.height)
                    }
                }
            }
            .scrollDismissesKeyboard(.interactively)
            .background(Color(.systemGroupedBackground))
            .navigationTitle(state.composing ? "Your note" : own ? "Your note" : "Note")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(state.busy == nil ? "Close" : "Please wait") { music.stop(); notes.close(); dismiss() }.disabled(state.busy != nil)
                }
                if enabled && state.composing {
                    ToolbarItem(placement: .confirmationAction) {
                        Button { writing = false; music.stop(); Task { await notes.share() } } label: {
                            if state.busy == .share { ProgressView().accessibilityLabel("Sharing note") }
                            else { Text("Post").bold() }
                        }
                        .disabled(!notes.canShare).accessibilityIdentifier("note.share")
                    }
                }
            }
        }
        .tint(Color.pigeon)
        .presentationDetents(detents)
        .presentationDragIndicator(.visible)
        .onPreferenceChange(NoteSheetHeight.self) { contentHeight = $0 }
        .interactiveDismissDisabled(state.busy != nil)
        .sheet(isPresented: $choosingMusic) {
            SongPicker(selection: state.song, music: music) { selection in notes.select(selection) }
        }
        .confirmationDialog("Delete note?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete note", role: .destructive) { music.stop(); Task { await notes.delete() } }
        } message: { Text("This removes the note for everyone who can see it.") }
        .task(id: model.online && scene == .active) {
            let source = model
            notes.configure(environment: { SongServices.context(source) }, ask: SongServices.bridge(source))
            music.configure(environment: { SongServices.context(source) }, ask: SongServices.bridge(source),
                            takeAudio: { source.player.stop() })
            if !state.composing, let target = notes.target, let song = SongSource(target) { music.play(song, automatic: true) }
            await notes.prepare()
        }
        .onChange(of: state.completed) { action in
            guard let action else { return }
            music.stop()
            refresh()
            switch action {
            case .share: Toast.say("Note shared")
            case .delete: Toast.say("Note deleted")
            case .reply: Toast.say("Reply sent")
            }
            dismiss()
        }
        .onChange(of: enabled) { if !$0 { music.stop(); notes.close(); dismiss() } }
        .onChange(of: model.accountGeneration) { _ in music.stop(); notes.close(); dismiss() }
        .onReceive(model.$hidden) { if $0 { music.stop(); notes.close(); dismiss() } }
        .onReceive(model.$accountBusy) { if $0 { music.stop(); notes.close(); dismiss() } }
        .onChange(of: model.session) { _ in music.stop() }
        .onChange(of: model.online) { if !$0 { music.stop() } }
        .onChange(of: scene) { if $0 != .active { music.stop() } }
        .onChange(of: state.composing) { _ in music.stop() }
        .onReceive(model.calls.$current) { if $0 != nil { music.stop() } }
        .onReceive(model.player.$playing) { if $0 { music.stop() } }
        .onDisappear { music.stop(); if !choosingMusic { notes.close() } }
    }

    private var offline: some View {
        Label("You’re offline. Your words will stay here while this sheet is open.", systemImage: "wifi.slash")
            .font(.subheadline).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("note.offline")
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                NoteAvatar(files: files, person: model.account ?? "", name: model.name.isEmpty ? "You" : model.name)
                Text("Share a thought").font(.title3.bold()).accessibilityAddTraits(.isHeader)
            }
            VStack(alignment: .trailing, spacing: 8) {
                ZStack(alignment: .topLeading) {
                    if state.text.isEmpty {
                        Text("What’s on your mind?").foregroundStyle(.secondary).padding(.horizontal, 5).padding(.top, 8)
                            .allowsHitTesting(false).accessibilityHidden(true)
                    }
                    TextEditor(text: Binding(get: { state.text }, set: { notes.text($0) }))
                        .frame(height: editorHeight).scrollContentBackground(.hidden)
                        .focused($writing).disabled(!state.mutable)
                        .accessibilityLabel("Note text").accessibilityHint("Up to 60 characters. Emoji can use more than one character.")
                        .accessibilityIdentifier("note.text")
                }
                .font(.title3)
                Text("\(state.remaining) characters left").font(.footnote.monospacedDigit()).foregroundStyle(.secondary)
                    .accessibilityIdentifier("note.remaining")
            }
            .padding(12).background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
            draftMusic
            audience
            if own {
                Text("Sharing a new note replaces your current note.").font(.footnote).foregroundStyle(.secondary)
                Button { writing = false; notes.showNote() } label: {
                    Text("Back to current note").frame(minHeight: 44)
                }.disabled(!state.mutable)
            }
        }
    }

    private var draftMusic: some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(spacing: 0) {
                if let song = state.song {
                    let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))
                    layout {
                        SongPlayButton(music: music, source: SongSource(song), title: song.track.title)
                            .disabled(!SongServices.context(model).readable || model.calls.active)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(song.track.title).font(.headline)
                            if !song.track.artist.isEmpty { Text(song.track.artist).font(.subheadline).foregroundStyle(.secondary) }
                            Text(SongTimeline.range(song)).font(.footnote.monospacedDigit()).foregroundStyle(.secondary)
                        }
                        .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                        Button { music.stop(); notes.removeSong() } label: {
                            Image(systemName: "xmark.circle.fill").font(.title2).frame(minWidth: 44, minHeight: 44)
                        }
                        .accessibilityLabel("Remove music").disabled(!state.mutable).accessibilityIdentifier("note.removeMusic")
                    }.padding(12)
                    Divider().padding(.leading, 16)
                }
                Button { writing = false; music.stop(); choosingMusic = true } label: {
                    HStack(spacing: 12) {
                        Label(state.song == nil ? "Add music" : "Change song or part", systemImage: "music.note")
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").font(.footnote.bold())
                    }
                    .frame(minHeight: 44).padding(.horizontal, 16).padding(.vertical, 4).contentShape(Rectangle())
                }
                .buttonStyle(.plain).foregroundStyle(Color.pigeon)
                .disabled(!model.online || !state.mutable || !model.sendingAllowed).accessibilityIdentifier("note.music")
            }
            .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
            if state.song != nil && music.phase == .failed {
                Text("Couldn’t play the song. Your chosen part is still in the draft.").font(.footnote).foregroundStyle(.secondary)
            }
        }
    }

    private var audience: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let selected = state.audience {
                Menu {
                    ForEach(state.choices) { choice in
                        Button { notes.choose(choice) } label: {
                            if choice == selected { Label(choice.name, systemImage: "checkmark") }
                            else { Text(choice.name) }
                        }
                    }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: selected == .anyone ? "globe" : "person.2")
                        Text("Share with: \(selected.name)")
                        Spacer()
                        Image(systemName: "chevron.down").font(.caption.bold())
                    }
                    .frame(minHeight: 44).padding(.horizontal, 16).padding(.vertical, 4)
                    .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
                }
                .disabled(!state.mutable).accessibilityIdentifier("note.audience")
                Text(selected.about).font(.footnote).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else if state.audienceLoading {
                ProgressView("Loading who can see your note…").frame(maxWidth: .infinity)
            }
            if let error = state.audienceError {
                Label(error, systemImage: "exclamationmark.circle").font(.footnote).foregroundStyle(.secondary)
            }
            if state.audience == nil && !state.audienceLoading || state.audienceError != nil {
                Button { Task { await notes.loadAudience() } } label: { Text("Load audience").frame(minHeight: 44) }
                    .disabled(!model.online || state.audienceLoading || !state.mutable)
            }
        }
        .frame(maxWidth: .infinity)
    }

    private func viewer(_ target: NoteTarget) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                NoteAvatar(files: files, person: target.person, name: own ? model.name : target.name)
                VStack(alignment: .leading, spacing: 4) {
                    Text(own ? "You" : target.name).font(.headline).accessibilityAddTraits(.isHeader)
                    if target.at.timeIntervalSince1970 > 0 {
                        Text(target.at, style: .relative).font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 12) {
                if !target.text.isEmpty {
                    Text(target.text).font(.title2).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading).padding(20)
                        .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
                        .accessibilityIdentifier("note.content")
                }
                if !target.title.isEmpty {
                    HStack(spacing: 12) {
                        if let song = SongSource(target) {
                            SongPlayButton(music: music, source: song, title: target.title)
                                .disabled(!SongServices.context(model).readable || model.calls.active || target.expired(at: Date()))
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            Label(target.title, systemImage: "music.note").font(.headline)
                            if !target.artist.isEmpty { Text(target.artist).font(.subheadline).foregroundStyle(.secondary) }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading).padding(12)
                    .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
                    .accessibilityElement(children: .contain)
                    if music.phase == .failed { Text("Couldn’t play the song. Tap Play to try again.").font(.footnote).foregroundStyle(.secondary) }
                }
            }
            TimelineView(.periodic(from: .now, by: 30)) { clock in
                if target.expired(at: clock.date) {
                    Text("This note has expired. Refresh your notes to check for a new one.")
                        .font(.subheadline).foregroundStyle(.secondary)
                    Button { refresh(); dismiss() } label: { Text("Refresh notes").frame(minHeight: 44) }
                } else if own { ownerActions }
                else { reply(to: target) }
            }
        }
    }

    private var ownerActions: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            Button(role: .destructive) { confirmDelete = true } label: {
                Group {
                    if state.busy == .delete { ProgressView().accessibilityLabel("Deleting note") }
                    else { Label("Delete", systemImage: "trash") }
                }.frame(maxWidth: .infinity, minHeight: 44)
            }
            .buttonStyle(.bordered).disabled(!notes.canDelete).accessibilityIdentifier("note.delete")
            Button { notes.compose(); Task { await notes.loadAudience() } } label: {
                Text("New note").frame(maxWidth: .infinity, minHeight: 44)
            }
                .buttonStyle(.borderedProminent).disabled(!state.mutable || !model.sendingAllowed)
                .accessibilityIdentifier("note.new")
        }
    }

    private func reply(to target: NoteTarget) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            if target.answer && state.thread != nil {
                HStack(alignment: .bottom, spacing: 12) {
                    TextField("Send message", text: Binding(get: { state.reply }, set: { notes.reply($0) }), axis: .vertical)
                        .lineLimit(1...4).padding(12).focused($writing)
                        .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 18))
                        .disabled(!state.mutable).accessibilityLabel("Reply to note").accessibilityIdentifier("note.reply")
                    Button { Task { await notes.sendReply() } } label: {
                        if state.busy == .reply { ProgressView().accessibilityLabel("Sending reply") }
                        else { Image(systemName: "arrow.up.circle.fill").font(.system(size: 34)) }
                    }
                    .frame(minWidth: 44, minHeight: 44).disabled(!notes.canReply)
                    .accessibilityLabel("Send reply").accessibilityIdentifier("note.send")
                }
            } else if state.findingThread { ProgressView("Finding your chat…") }
            else if let error = state.threadError {
                Text(error).font(.footnote).foregroundStyle(.secondary)
                Button { Task { await notes.findThread() } } label: { Text("Find chat again").frame(minHeight: 44) }.disabled(!model.online)
            } else {
                Text(target.answer ? "Start a conversation from New message to reply to this person." : "Replies aren’t available for this note.")
                    .font(.subheadline).foregroundStyle(.secondary)
            }
            if state.thread != nil {
                Button { openChat() } label: { Text("Open chat").frame(maxWidth: .infinity, minHeight: 44) }
                    .buttonStyle(.bordered).disabled(state.busy != nil)
            }
        }
    }

    private func result(_ message: String) -> some View {
        VStack(spacing: 12) {
            Label(message, systemImage: "exclamationmark.circle").font(.subheadline)
                .foregroundStyle(.secondary).accessibilityIdentifier("note.result")
            if state.unconfirmed != nil {
                Button {
                    if state.unconfirmed == .reply { openChat() } else { refresh(); dismiss() }
                } label: {
                    Text(state.unconfirmed == .reply ? "Check chat" : "Refresh notes").frame(minHeight: 44)
                }
                .disabled(state.unconfirmed == .reply && state.thread == nil)
            }
        }
        .accessibilityElement(children: .contain)
    }

    private func openChat() {
        guard let thread = state.thread else { return }
        dismiss()
        Task { await model.show(thread: thread) }
    }
}

@MainActor private struct NoteAvatar: View {
    let files: StoryFiles
    let person: String, name: String
    var body: some View {
        StoryAvatar(person: StoryPerson(id: person, name: name, up: false, seenFirst: true), files: files, size: 52)
            .overlay(Circle().strokeBorder(Color.pigeon.opacity(0.14), lineWidth: 3))
    }
}

private struct NoteSheetHeight: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}
