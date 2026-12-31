import SwiftUI

extension Model {
    var storyEnvironment: StoryEnvironment {
        StoryEnvironment(enabled: Choice.on("stories"), online: online,
            foreground: !hidden && UIApplication.shared.applicationState == .active, account: account, session: session)
    }

    func storyChange(_ command: StoryCommand, from origin: StoryEnvironment) async -> StoryMutation {
        await StoryActions.send(command, from: origin, current: { self.storyEnvironment }, ask: { operation, fields, thread in
            try await self.ask(operation, fields.mapValues { Optional<Any>($0) }, in: thread, slow: true)
        })
    }
}

/// Reads only while the optional tray is in front. No story media is prefetched.
@MainActor final class StoryFeed: ObservableObject {
    @Published private(set) var people: [StoryPerson] = []
    @Published private(set) var loading = false
    @Published private(set) var problem = ""
    private(set) var files = StoryFiles()
    private var reads = StoryReads()
    private var scope = "", turn = UUID(), due = Date.distantPast

    func cancel() { turn = UUID(); loading = false }

    func refresh(_ model: Model, force: Bool = false) async {
        guard model.storyEnvironment.readable, let account = model.account else { return }
        let key = account + ":" + String(model.session ?? 0)
        if scope != key {
            cancel()
            files.close(); files = StoryFiles()
            scope = key; people = []; reads = StoryReads(); due = .distantPast
        }
        guard !loading, force || Date() >= due else { return }
        loading = true; problem = ""
        let mine = turn
        defer { if turn == mine { loading = false } }
        async let tray = model.ask("story_tray", slow: true)
        async let own = model.ask("story_own", slow: true)
        let trayLines = (try? await tray)?["lines"] as? [String]
        let ownLines = (try? await own)?["lines"] as? [String]
        guard current(model, account, mine) else { return }
        let held = people
        if let trayLines {
            var found = StoryLines.people(trayLines, account: account).filter { !$0.own }
            if let ownLines, let me = StoryLines.people(ownLines, account: account).first(where: \.own) { found.insert(me, at: 0) }
            else if let me = held.first(where: \.own) { found.insert(me, at: 0) }
            for index in found.indices {
                if found[index].up { found[index].cards = held.first { $0.id == found[index].id }?.cards }
                else { found[index].cards = [] }
            }
            people = found
        } else if let ownLines, let me = StoryLines.people(ownLines, account: account).first(where: \.own) {
            people.removeAll { $0.own }; people.insert(me, at: 0)
        }
        if !people.contains(where: \.own) {
            people.insert(StoryPerson(id: account, name: model.name.isEmpty ? "You" : model.name, up: false, seenFirst: true, own: true, cards: []), at: 0)
        }
        if trayLines == nil { problem = "Couldn’t load stories. Tap to try again." }
        // Five owners per Rust request, capped to the same forty as Android.
        for group in StoryLines.groups(people) {
            guard current(model, account, mine) else { return }
            if let lines = (try? await model.ask("story_cards", ["people": group], slow: true))?["lines"] as? [String] {
                guard current(model, account, mine) else { return }
                StoryLines.fill(&people, asked: group, lines: lines, opened: reads.opened)
            } else if current(model, account, mine) { problem = "Some stories couldn’t load. Tap to try again." }
        }
        guard current(model, account, mine) else { return }
        due = Date().addingTimeInterval(problem.isEmpty ? (model.sparing ? 1800 : 600) : 70)
        loading = false
    }

    func cards(for person: String, model: Model) async -> StoryPerson? {
        guard model.storyEnvironment.readable, let account = model.account else { return nil }
        if let loaded = people.first(where: { $0.id == person }), loaded.cards != nil { return loaded }
        let mine = turn
        guard let lines = (try? await model.ask("story_cards", ["people": [person]], slow: true))?["lines"] as? [String],
              current(model, account, mine) else { return nil }
        StoryLines.fill(&people, asked: [person], lines: lines, opened: reads.opened)
        return people.first { $0.id == person }
    }

    /// Mutations can settle before the new own bucket appears. Only these reads may repeat.
    func refreshOwn(_ model: Model) async {
        guard model.storyEnvironment.readable, let account = model.account,
              scope == account + ":" + String(model.session ?? 0) else { return }
        let mine = turn
        guard let lines = (try? await model.ask("story_own", slow: true))?["lines"] as? [String],
              current(model, account, mine), var own = StoryLines.people(lines, account: account).first(where: \.own) else { return }
        if own.up {
            own.cards = people.first(where: \.own)?.cards
            if let cards = (try? await model.ask("story_cards", ["people": [account]], slow: true))?["lines"] as? [String] {
                guard current(model, account, mine) else { return }
                var me = [own]
                StoryLines.fill(&me, asked: [account], lines: cards, opened: reads.opened)
                own = me[0]
            }
        } else { own.cards = [] }
        guard current(model, account, mine) else { return }
        people.removeAll { $0.own }; people.insert(own, at: 0)
    }

    /// Called only once media is actually visible or a video has started.
    func viewed(_ card: StoryCard, own: Bool, model: Model) async {
        guard model.storyEnvironment.readable, scope == (model.account ?? "") + ":" + String(model.session ?? 0) else { return }
        guard card.kind != .note, let owner = people.first(where: { $0.id == card.person }), owner.own == own,
              owner.stories.contains(where: { $0.id == card.id }) else { return }
        let sharing = Choice.on(Choice.receipts, or: true)
        let tell = reads.view(card.id, own: own, sharing: sharing, online: model.online)
        for person in people.indices {
            for index in people[person].cards?.indices ?? 0..<0 where people[person].cards?[index].id == card.id {
                people[person].cards?[index].seen = true
            }
        }
        guard tell, let account = model.account else { return }
        let mine = turn
        // The same receipt switch controls both platforms; setting it never itself marks a story.
        guard (try? await model.ask("activity", ["share": sharing])) != nil, current(model, account, mine),
              Choice.on(Choice.receipts, or: true) else { return }
        _ = try? await model.ask("story_seen", ["story": card.id], slow: true)
    }

    private func current(_ model: Model, _ account: String, _ mine: UUID) -> Bool {
        !Task.isCancelled && turn == mine && model.account == account && model.storyEnvironment.readable
            && scope == account + ":" + String(model.session ?? 0)
    }
}

/// Ephemeral files named only by opaque story/person IDs; Rust resolves every remote address.
@MainActor final class StoryFiles {
    private let directory = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-stories-" + UUID().uuidString, isDirectory: true)
    private var kept: [String: URL] = [:]
    private var closed = false
    private var account: String?
    private var session: Int?

    func media(_ story: StoryCard, model: Model, still: Bool = false) async -> URL? {
        await fetch("story_file", key: story.id + (still ? ":still" : ":file"), fields: ["story": story.id, "still": still], ending: story.kind == .video && !still ? "mp4" : "jpg", model: model)
    }

    func face(_ person: String, model: Model) async -> URL? {
        await fetch("story_face", key: "face:" + person, fields: ["person": person], ending: "jpg", model: model)
    }

    func close() { closed = true; kept = [:]; try? FileManager.default.removeItem(at: directory) }

    private func fetch(_ operation: String, key: String, fields: [String: Any?], ending: String, model: Model) async -> URL? {
        guard !closed, Choice.on("stories"), let account = model.account else { return nil }
        if self.account == nil { self.account = account; session = model.session }
        guard self.account == account, session == model.session else { return nil }
        if let cached = kept[key], FileManager.default.fileExists(atPath: cached.path) { return cached }
        guard model.storyEnvironment.readable else { return nil }
        let session = model.session
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
            let file = directory.appendingPathComponent(UUID().uuidString).appendingPathExtension(ending)
            var question = fields; question["to"] = file.path
            _ = try await model.ask(operation, question, slow: true)
            guard !closed, !Task.isCancelled, Choice.on("stories"), model.account == account, model.session == session else {
                try? FileManager.default.removeItem(at: file)
                if closed { try? FileManager.default.removeItem(at: directory) }
                return nil
            }
            guard let bytes = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize, bytes > 0 else { return nil }
            kept[key] = file
            return file
        } catch { return nil }
    }

    deinit { try? FileManager.default.removeItem(at: directory) }
}

@MainActor struct StoryTray: View {
    @EnvironmentObject private var model: Model
    @Environment(\.scenePhase) private var scene
    @StateObject private var feed = StoryFeed()
    @State private var viewing: StoryPresentation?
    @State private var note: NotePresentation?
    @State private var writingPhoto = false
    @State private var choosing = false
    @State private var opening = false
    @State private var followup: Task<Void, Never>?
    let refresh: Int

    private struct NotePresentation: Identifiable { let id = UUID(); let entry: NoteEntry? }
    private var ready: Bool { model.online && scene == .active && !model.hidden && model.tab == 0 && model.path.isEmpty }
    private var loadKey: String { "\(model.account ?? ""):\(model.session ?? 0):\(ready)" }
    private var me: StoryPerson? { feed.people.first(where: \.own) }
    private var people: [StoryPerson] {
        if feed.people.contains(where: \.own) { return feed.people }
        guard let account = model.account else { return [] }
        return [StoryPerson(id: account, name: model.name.isEmpty ? "You" : model.name, up: false, seenFirst: true, own: true, cards: [])] + feed.people
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Notes and stories").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                if feed.loading || opening { ProgressView().controlSize(.mini) }
                Spacer()
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(alignment: .bottom, spacing: 16) {
                    ForEach(people) { person in
                        VStack(spacing: 6) {
                            if let entry = person.note {
                                Button { showNote(entry) } label: {
                                    Text(entry.words).font(.caption2).lineLimit(3).multilineTextAlignment(.center)
                                        .padding(7).frame(width: 92, height: 60).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 14))
                                }
                                .accessibilityLabel("\(person.name)’s note: \(entry.words)")
                            } else if person.own {
                                Button { note = NotePresentation(entry: nil) } label: {
                                    Text("Share a note").font(.caption2).foregroundStyle(.secondary).frame(width: 92, height: 60)
                                }
                                .disabled(!model.online)
                            } else { Color.clear.frame(width: 92, height: 60).accessibilityHidden(true) }
                            Button { if person.own { choosing = true } else { open(person) } } label: {
                                VStack(spacing: 6) {
                                    StoryAvatar(person: person, files: feed.files, size: 58)
                                        .padding(4).overlay(Circle().strokeBorder(person.ring ? person.unseen ? Color.pigeon : Color.secondary.opacity(0.45) : Color.clear, lineWidth: 2))
                                        .overlay(alignment: .bottomTrailing) {
                                            if person.own { Image(systemName: "plus.circle.fill").foregroundStyle(.white, Color.pigeon).font(.title3).background(.background, in: Circle()) }
                                        }
                                    Text(person.own ? "Your story" : person.name).font(.caption).lineLimit(1).frame(width: 92)
                                }
                            }
                            .accessibilityLabel(person.own ? "Your notes and story" : person.name + (person.unseen ? ", unread story" : person.ring ? ", story" : ""))
                        }
                    }
                }
                .padding(.vertical, 3)
            }
            if !feed.problem.isEmpty { Button(feed.problem) { reload() }.font(.caption).foregroundStyle(.secondary) }
            if !model.online { Text("Connect to load notes and stories.").font(.caption).foregroundStyle(.secondary) }
        }
        .accessibilityIdentifier("story.tray")
        .buttonStyle(.plain).listRowSeparator(.hidden)
        .task(id: loadKey) {
            guard ready else { feed.cancel(); return }
            while !Task.isCancelled && ready {
                await feed.refresh(model)
                do { try await Task.sleep(nanoseconds: 60_000_000_000) } catch { return }
            }
        }
        .onChange(of: refresh) { _ in reload() }
        .onDisappear { feed.cancel(); followup?.cancel() }
        .confirmationDialog("Your notes and story", isPresented: $choosing, titleVisibility: .visible) {
            if let me, !me.stories.isEmpty { Button("View story") { open(me) } }
            if let entry = me?.note { Button("View note") { showNote(entry) } }
            Button("New note") { note = NotePresentation(entry: nil) }
            Button("Add photo to story") { writingPhoto = true }.disabled(!model.online)
            Button("Cancel", role: .cancel) {}
        }
        .sheet(item: $note) { shown in NoteSheet(entry: shown.entry, refresh: { changed() }) }
        .fullScreenCover(item: $viewing, onDismiss: { reload() }) { shown in StoryViewer(presentation: shown, feed: feed, changed: { changed() }) }
        .fullScreenCover(isPresented: $writingPhoto, onDismiss: { reload() }) { StoryComposer(refresh: { changed() }) }
    }

    private func reload() { guard ready else { return }; Task { await feed.refresh(model, force: true) } }

    private func changed() {
        followup?.cancel()
        let origin = model.storyEnvironment
        followup = Task {
            for attempt in 0..<4 {
                if attempt > 0 { do { try await Task.sleep(nanoseconds: 4_000_000_000) } catch { return } }
                guard !Task.isCancelled, ready, origin.accepts(model.storyEnvironment) else { return }
                await feed.refreshOwn(model)
            }
        }
    }

    private func showNote(_ entry: NoteEntry) {
        guard !opening else { return }
        opening = true
        let account = model.account, session = model.session
        Task {
            defer { opening = false }
            var entry = entry
            if !entry.own { entry.thread = (try? await model.ask("chat_with", ["person": entry.person]))?.words("thread") }
            guard Choice.on("stories"), model.account == account, model.session == session else { return }
            note = NotePresentation(entry: entry)
        }
    }

    private func open(_ person: StoryPerson) {
        guard !opening else { return }
        opening = true
        Task {
            defer { opening = false }
            guard let loaded = await feed.cards(for: person.id, model: model) else { Toast.say("Couldn’t load this story. Check your connection."); return }
            if !loaded.stories.isEmpty {
                let group = loaded.own ? [loaded] : feed.people.filter { !$0.own }
                viewing = StoryPresentation(people: group, start: loaded.id)
            } else if let entry = loaded.note {
                note = NotePresentation(entry: entry)
            } else if loaded.own { choosing = true }
            else { model.way.append(.person(loaded.id, loaded.name)) }
        }
    }
}

struct StoryPresentation: Identifiable {
    let id = UUID()
    let people: [StoryPerson]
    let start: String
}

@MainActor struct StoryAvatar: View {
    @EnvironmentObject private var model: Model
    let person: StoryPerson
    let files: StoryFiles
    var size = 40.0
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            Circle().fill(Color.pigeon.opacity(0.8))
            if let image { Image(uiImage: image).resizable().scaledToFill() }
            else { Text(person.name.split(separator: " ").prefix(2).compactMap(\.first).map(String.init).joined()).font(.system(size: size * 0.34, weight: .semibold)).foregroundStyle(.white) }
        }
        .frame(width: size, height: size).clipShape(Circle()).accessibilityHidden(true)
        .task(id: person.id + ":" + String(model.session ?? 0)) {
            if let file = await files.face(person.id, model: model), !Task.isCancelled { image = await Pictures.load(file, edge: 180) }
        }
    }
}
