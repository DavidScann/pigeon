import SwiftUI
import ImageIO

@MainActor enum SongServices {
    static func context(_ model: Model) -> NoteEnvironment {
        NoteEnvironment(enabled: Choice.on("stories") && !model.hidden && !model.accountBusy, online: model.online,
                        account: model.account, session: model.session, shareActivity: model.activitySharing,
                        foreground: UIApplication.shared.applicationState == .active && UIApplication.shared.isProtectedDataAvailable,
                        sendingAllowed: model.sendingAllowed, generation: model.accountGeneration, sparing: model.sparing,
                        callActive: model.calls.active, otherAudio: model.player.current != nil)
    }

    static func bridge(_ model: Model) -> NoteController.Bridge {
        { operation, fields, thread in
            try await model.ask(operation, fields.mapValues { Optional<Any>($0) }, in: thread, slow: true)
        }
    }
}

/// Done chooses a clip locally. The note sheet's separate Post action is the only publication.
@MainActor struct SongPicker: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("stories") private var enabled = false
    @StateObject private var catalog = SongCatalog()
    @ObservedObject var music: NoteSong
    @State private var query = ""
    @State private var selection: SongSelection?
    @State private var positioned = false
    @State private var heard = false
    @State private var began = false
    @State private var clipHeight: CGFloat = 440
    private let chosen: (SongSelection) -> Void

    init(selection: SongSelection?, music: NoteSong, chosen: @escaping (SongSelection) -> Void) {
        _selection = State(initialValue: selection); _positioned = State(initialValue: selection != nil)
        self.music = music; self.chosen = chosen
    }

    var body: some View {
        NavigationStack {
            Group {
                if let selection { clip(selection) }
                else { browse }
            }
            .navigationTitle(selection == nil ? "Music" : "Choose a part")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    if selection != nil {
                        Button { music.stop(); self.selection = nil } label: { Label("Back to music", systemImage: "chevron.left") }
                    } else { Button("Cancel") { dismiss() } }
                }
                if let selection {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { music.stop(); chosen(selection); dismiss() }
                            .bold().disabled(!selection.valid || !SongServices.context(model).readable)
                            .accessibilityIdentifier("song.done")
                    }
                }
            }
        }
        .tint(Color.pigeon)
        .presentationDetents(selection == nil || typeSize.isAccessibilitySize ? [.large] : [.height(max(400, min(680, clipHeight + 64))), .large])
        .presentationDragIndicator(.visible)
        .onPreferenceChange(SongClipHeight.self) { clipHeight = $0 }
        .task(id: query) {
            catalog.configure(environment: { SongServices.context(model) }, ask: SongServices.bridge(model))
            if !began {
                began = true
                if let selection { music.play(SongSource(selection)) }
            }
            if !query.isEmpty {
                do { try await Task.sleep(nanoseconds: 350_000_000) } catch { return }
            }
            await catalog.search(query)
        }
        .onChange(of: query) { words in
            catalog.cancelSearch()
            let clipped = NoteRules.clipped(words, to: 512)
            if clipped != words { query = clipped }
        }
        .onChange(of: catalog.tracks) { tracks in
            guard var picked = selection, let track = tracks.first(where: { $0.id == picked.track.id }) else { return }
            picked.track = track
            if !positioned && !heard, let point = track.points.first { picked.from = point }
            let moved = picked.from != selection?.from
            selection = picked
            if moved && music.phase == .loading { music.play(SongSource(picked)) }
        }
        .onChange(of: music.phase) { if $0 == .playing && music.source?.id == selection?.track.id { heard = true } }
        .onChange(of: model.accountGeneration) { _ in music.stop(); dismiss() }
        .onChange(of: model.session) { _ in catalog.cancelSearch(); music.stop() }
        .onReceive(model.$hidden) { if $0 { music.stop(); dismiss() } }
        .onReceive(model.$accountBusy) { if $0 { music.stop(); dismiss() } }
        .onChange(of: enabled) { if !$0 { music.stop(); dismiss() } }
        .onChange(of: scene) { if $0 != .active { catalog.cancelSearch(); music.stop() } }
        .onChange(of: model.online) { if !$0 { catalog.cancelSearch(); music.stop() } }
        .onReceive(model.calls.$current) { if $0 != nil { music.stop() } }
        .onReceive(model.player.$playing) { if $0 { music.stop() } }
        .onDisappear { catalog.close(); music.stop() }
    }

    private var browse: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                TextField("Search music or artists", text: $query)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().submitLabel(.search)
                    .accessibilityIdentifier("song.search")
            }
            .font(.body).frame(minHeight: 44).padding(.horizontal, 12)
            .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 12))
            .padding(.horizontal, 16).padding(.vertical, 8)
            List {
                if catalog.loading { ProgressView("Loading music…") }
                if let message = catalog.message {
                    Text(message).foregroundStyle(.secondary)
                    Button("Try again") { Task { await catalog.search(query) } }.disabled(!model.online)
                }
                ForEach(groups) { group in
                    Section {
                        ForEach(group.tracks) { track in trackRow(track) }
                    } header: {
                        if !group.title.isEmpty { Text(group.title).textCase(nil) }
                    }
                }
            }
            .pigeonGroups().scrollDismissesKeyboard(.interactively)
            if music.phase == .failed {
                Text("Couldn’t play the song. Tap Play to try again.").font(.footnote).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 8)
            }
        }
        .background(Color(.systemGroupedBackground))
    }

    private var groups: [SongGroup] {
        var result = [SongGroup]()
        for track in catalog.tracks {
            if result.last?.title == track.section { result[result.count - 1].tracks.append(track) }
            else { result.append(SongGroup(id: result.count, title: track.section, tracks: [track])) }
        }
        return result
    }

    private func trackRow(_ track: SongTrack) -> some View {
        HStack(spacing: 12) {
            Button { open(track) } label: {
                HStack(spacing: 12) {
                    Image(systemName: "music.note").font(.title3).foregroundStyle(Color.pigeon)
                        .frame(width: 36, height: 40).background(Color.pigeon.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(track.title).font(.headline).foregroundStyle(.primary)
                        Text([track.artist, SongTimeline.clock(track.duration)].filter { !$0.isEmpty }.joined(separator: " · "))
                            .font(.subheadline).foregroundStyle(.secondary)
                    }.fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }.frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain).accessibilityIdentifier("song.choose." + track.id)
            SongPlayButton(music: music, source: SongSource(SongSelection(track: track)), title: track.title)
        }.pigeonPhotoRow()
    }

    private func open(_ track: SongTrack) {
        let selection = SongSelection(track: track)
        self.selection = selection; positioned = false; heard = false
        music.play(SongSource(selection))
    }

    private func clip(_ selection: SongSelection) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12)) : AnyLayout(HStackLayout(spacing: 16))
                layout {
                    SongCover(song: selection.track.id).frame(width: 88, height: 88)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(selection.track.title).font(.title2.bold())
                        if !selection.track.artist.isEmpty { Text(selection.track.artist).font(.body).foregroundStyle(.secondary) }
                    }.fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                    SongPlayButton(music: music, source: SongSource(selection), title: selection.track.title)
                }
                SongClipTimeline(selection: Binding(get: { self.selection ?? selection }, set: { self.selection = $0 }),
                                 position: music.source == SongSource(selection) ? music.position : selection.from,
                                 move: { position, settled in
                    positioned = true
                    var picked = selection; picked.from = position
                    self.selection = picked
                    if settled { music.play(SongSource(picked)) } else { music.stop() }
                })
                .padding(16).background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
                if music.phase == .failed { Text("Couldn’t play the song. You can still choose this part or try Play again.").font(.footnote).foregroundStyle(.secondary) }
                Text("Choose up to 30 seconds. Done adds this music to your draft.").font(.footnote).foregroundStyle(.secondary)
                if model.sparing { Text("Data saver is on. Music loads when you choose or play it.").font(.footnote).foregroundStyle(.secondary) }
            }.padding(20).frame(maxWidth: 560).frame(maxWidth: .infinity)
                .background {
                    GeometryReader { area in Color.clear.preference(key: SongClipHeight.self, value: area.size.height) }
                }
        }
        .background(Color(.systemGroupedBackground))
    }
}

@MainActor struct SongPlayButton: View {
    @ObservedObject var music: NoteSong
    let source: SongSource
    var title = "music"
    private var active: Bool { music.source == source && (music.phase == .playing || music.phase == .loading) }

    var body: some View {
        Button { music.toggle(source) } label: {
            if active && music.phase == .loading { ProgressView().frame(width: 44, height: 44) }
            else { Image(systemName: active ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 38)).frame(width: 44, height: 44) }
        }
        .buttonStyle(.plain).accessibilityLabel((active ? "Pause " : "Play ") + title)
        .accessibilityIdentifier("song.play")
    }
}

/// Optional artwork never causes an automatic download in data saver. Audio is always in memory.
@MainActor private struct SongCover: View {
    @EnvironmentObject private var model: Model
    let song: String
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 18).fill(Color.pigeon.opacity(0.12))
            if let image { Image(uiImage: image).resizable().scaledToFit().padding(8) }
            else { Image(systemName: "music.note").font(.system(size: 52)).foregroundStyle(Color.pigeon) }
        }
        .clipShape(RoundedRectangle(cornerRadius: 18)).accessibilityHidden(true)
        .task(id: song + ":" + String(model.accountGeneration) + ":" + String(model.session ?? 0) + ":" + String(model.sparing)) {
            image = nil
            let context = SongServices.context(model)
            guard context.readable, !context.sparing, !Task.isCancelled else { return }
            let directory = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-song-cover-" + UUID().uuidString)
            let file = directory.appendingPathComponent("cover.jpg")
            defer { try? FileManager.default.removeItem(at: directory) }
            do {
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.complete])
                _ = try await model.ask("story_cover", ["song": song, "to": file.path], slow: true)
                let current = SongServices.context(model)
                guard !Task.isCancelled, current.readable, !current.sparing, current.sameAccount(as: context),
                      let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize, (1...1_048_576).contains(size) else { return }
                guard let source = CGImageSourceCreateWithURL(file as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
                      let thumbnail = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                        kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                        kCGImageSourceThumbnailMaxPixelSize: 320
                      ] as CFDictionary) else { return }
                image = UIImage(cgImage: thumbnail)
            } catch { /* A cover is optional. */ }
        }
    }
}

private struct SongGroup: Identifiable {
    let id: Int
    let title: String
    var tracks: [SongTrack]
}

private struct SongClipHeight: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}
