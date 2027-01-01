import SwiftUI

/// Notes have their own bubble. The avatar has only the action its story or contact needs.
enum StoryAvatarAction: Equatable {
    case story, addPhoto, chat, profile

    init(_ person: StoryPerson, hasContact: Bool, storiesUnavailable: Bool = false) {
        if person.ring || storiesUnavailable { self = .story }
        else if person.own { self = .addPhoto }
        else { self = hasContact ? .chat : .profile }
    }

    var hint: String {
        switch self {
        case .story: return "Open story"
        case .addPhoto: return "Choose a photo for your story"
        case .chat: return "Open chat"
        case .profile: return "Open profile"
        }
    }
}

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
    @Published private(set) var settled = false
    @Published private(set) var problems = StoryProblems()
    var problem: String { problems.message }
    private(set) var files = StoryFiles()
    private var reads = StoryReads()
    private var scope = "", turn = UUID(), ownTurn = UUID(), due = Date.distantPast
    private var cardTurns: [String: UUID] = [:]
    private var requested = false
    private var ownNotesLoaded = true, ownStoriesLoaded = true
    private enum ReadEvent { case tray(StoryRead), own(StoryRead), cards }

    func matches(_ model: Model) -> Bool { scope == (model.account ?? "") + ":" + String(model.session ?? 0) }

    /// Returning to Chats may retry an interrupted read immediately. Late responses stay invalid.
    func cancel() {
        if loading { due = .distantPast }
        turn = UUID(); ownTurn = UUID(); loading = false; requested = false
    }

    func synchronize(_ model: Model) {
        let key = (model.account ?? "") + ":" + String(model.session ?? 0)
        guard scope != key else { return }
        cancel()
        files.close(); files = StoryFiles()
        scope = key; people = []; reads = StoryReads(); problems = StoryProblems(); settled = false; due = .distantPast
        cardTurns = [:]; ownNotesLoaded = true; ownStoriesLoaded = true
    }

    func refresh(_ model: Model, force: Bool = false) async {
        synchronize(model)
        guard !Task.isCancelled, model.storyEnvironment.readable, let account = model.account else { return }
        // A pull to refresh or Retry during a slow read must not disappear. Coalesce those taps.
        if loading { if force { requested = true }; return }
        guard force || Date() >= due else { return }
        turn = UUID()
        let mine = turn
        loading = true; due = .distantPast
        defer { if turn == mine { loading = false } }
        var retry = force
        repeat {
            let retryTray = retry && problems.tray
            retry = true
            requested = false; problems = StoryProblems()
            let ownTicket = ownTurn
            // Start cards as soon as either listing arrives. The separate own-note lookup can
            // fail or run slowly without holding every friend's note and story behind it.
            await withTaskGroup(of: ReadEvent.self) { work in
                work.addTask { @MainActor in .tray(await self.read("story_tray", retryTray ? ["retry": true] : [:], model: model)) }
                work.addTask { @MainActor in .own(await self.read("story_own", model: model)) }
                var pending: [[String]] = [], lanes = 0
                var trayArrived = false, ownArrived = false
                var extraOwner: String?
                for await event in work {
                    guard current(model, account, mine) else { work.cancelAll(); break }
                    switch event {
                    case .tray(let result):
                        applyTray(result, account: account)
                        trayArrived = true
                        if !problems.tray {
                            let friends = people.filter { !$0.own && $0.up }
                            // Reserve one of the forty slots for the account's own updates.
                            pending += StoryLines.groups(Array(friends.prefix(StoryLines.most - 1)))
                            extraOwner = friends.dropFirst(StoryLines.most - 1).first?.id
                        }
                    case .own(let result):
                        ownArrived = true
                        if ownTurn == ownTicket {
                            applyOwn(result, account: account)
                            if !problems.own, people.first(where: \.own)?.up == true { pending.insert([account], at: 0) }
                        }
                    case .cards: lanes -= 1
                    }
                    if trayArrived && ownArrived, people.first(where: \.own)?.up != true, let extra = extraOwner {
                        if let last = pending.indices.last, pending[last].count < StoryLines.together { pending[last].append(extra) }
                        else { pending.append([extra]) }
                        extraOwner = nil
                    }
                    // Match Android's two lanes and Rust's maximum of five owners per request.
                    while lanes < 2 && !pending.isEmpty {
                        let ids = pending.removeFirst()
                        lanes += 1
                        work.addTask { @MainActor in
                            await self.loadCards(ids, model: model, account: account, turn: mine)
                            return .cards
                        }
                    }
                }
            }
            guard current(model, account, mine) else { return }
            if !people.contains(where: \.own) {
                people.insert(StoryPerson(id: account, name: model.name.isEmpty ? "You" : model.name, up: false, seenFirst: true, own: true), at: 0)
            }
            settled = true
            due = Date().addingTimeInterval(problem.isEmpty ? (model.sparing ? 1800 : 600) : 70)
        } while requested && current(model, account, mine)
    }

    func cards(for person: String, model: Model) async -> StoryPerson? {
        guard !Task.isCancelled, model.storyEnvironment.readable, let account = model.account,
              current(model, account, turn), let loaded = people.first(where: { $0.id == person }) else { return nil }
        if loaded.cards != nil && !problems.people.contains(person) && (!loaded.own || !problems.own) { return loaded }
        let mine = turn
        if loaded.own { await refreshOwn(model) }
        else { await loadCards([person], model: model, account: account, turn: mine) }
        guard current(model, account, mine), var found = people.first(where: { $0.id == person }),
              found.cards != nil, !found.own || !problems.own else { return nil }
        // A failed note read must not prevent watching a successfully loaded photo (or vice versa).
        found.cards?.removeAll { $0.kind == .note ? problems.notes.contains(person) : problems.stories.contains(person) }
        return problems.people.contains(person) && found.cards?.isEmpty == true ? nil : found
    }

    /// Mutations can settle before the new own bucket appears. Only these reads may repeat.
    func refreshOwn(_ model: Model) async {
        guard !Task.isCancelled, model.storyEnvironment.readable, let account = model.account, current(model, account, turn) else { return }
        let mine = turn
        ownTurn = UUID()
        let ticket = ownTurn
        // Invalidate a previous row read of this owner before it can overwrite the new note.
        cardTurns[account] = UUID()
        let result = await read("story_own", model: model)
        guard current(model, account, mine), ownTurn == ticket else { return }
        applyOwn(result, account: account)
        if !problems.own, people.first(where: \.own)?.up == true {
            await loadCards([account], model: model, account: account, turn: mine)
        }
        if !problem.isEmpty { due = .distantPast }
    }

    private func read(_ operation: String, _ fields: [String: Any?] = [:], model: Model) async -> StoryRead {
        guard !Task.isCancelled else { return StoryRead(nil) }
        return StoryRead(try? await model.ask(operation, fields, slow: true))
    }

    private func applyTray(_ result: StoryRead, account: String) {
        guard let lines = result.lines else { problems.tray = true; return }
        let listed = StoryLines.people(lines, account: account)
        guard lines.isEmpty || !listed.isEmpty else { problems.tray = true; return }
        let held = people
        people = held.filter(\.own) + listed.filter { !$0.own }.map { person in
            var person = person
            person.cards = person.up ? held.first { $0.id == person.id }?.cards : []
            return person
        }
    }

    private func applyOwn(_ result: StoryRead, account: String) {
        guard let lines = result.lines, var own = StoryLines.people(lines, account: account).first(where: \.own) else { problems.own = true; return }
        problems.own = false
        ownNotesLoaded = result.notesLoaded; ownStoriesLoaded = result.storiesLoaded
        problems.record(result, for: [account])
        let held = people.first(where: \.own)?.cards
        own.cards = own.up || !result.notesLoaded || !result.storiesLoaded ? held : []
        // A partial response may confirm an empty story bucket while notes remain unavailable.
        if !own.up, result.storiesLoaded || result.notesLoaded {
            var me = [own]
            StoryLines.fill(&me, asked: [account], lines: [], opened: reads.opened, notesLoaded: result.notesLoaded, storiesLoaded: result.storiesLoaded)
            own = me[0]
        }
        people.removeAll { $0.own }; people.insert(own, at: 0)
    }

    private func loadCards(_ ids: [String], model: Model, account: String, turn mine: UUID) async {
        guard current(model, account, mine) else { return }
        let ticket = UUID()
        for id in ids { cardTurns[id] = ticket }
        let result = await read("story_cards", ["people": ids], model: model)
        guard current(model, account, mine) else { return }
        for id in ids where cardTurns[id] == ticket {
            guard let lines = result.lines, lines.allSatisfy({ StoryCard($0) != nil }) else {
                problems.record(StoryRead(nil), for: [id]); continue
            }
            let bucket = !result.missingBuckets.contains(id)
            let notes = result.notesLoaded && (id == account ? ownNotesLoaded : bucket)
            let stories = bucket && result.storiesLoaded && (id != account || ownStoriesLoaded)
            StoryLines.fill(&people, asked: [id], lines: lines, opened: reads.opened, notesLoaded: notes, storiesLoaded: stories)
            problems.record(StoryRead(["lines": lines, "notes_loaded": notes, "stories_loaded": stories]), for: [id])
        }
    }

    /// Called only once media is actually visible or a video has started.
    func viewed(_ card: StoryCard, own: Bool, model: Model) async {
        guard model.storyEnvironment.readable, scope == (model.account ?? "") + ":" + String(model.session ?? 0) else { return }
        guard card.kind != .note, let owner = people.first(where: { $0.id == card.person }), owner.own == own,
              owner.stories.contains(where: { $0.id == card.id }) else { return }
        let sharing = model.activitySharing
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
              model.activitySharing else { return }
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

    /// A corrupt download must not turn the viewer’s Retry into another decode of the same file.
    func discard(_ story: StoryCard) {
        for key in [story.id + ":file", story.id + ":still"] {
            if let file = kept.removeValue(forKey: key) { try? FileManager.default.removeItem(at: file) }
        }
    }

    private func fetch(_ operation: String, key: String, fields: [String: Any?], ending: String, model: Model) async -> URL? {
        guard !closed, !Task.isCancelled, Choice.on("stories"), let account = model.account else { return nil }
        if self.account == nil { self.account = account; session = model.session }
        guard self.account == account, session == model.session else { return nil }
        if let cached = kept[key], FileManager.default.fileExists(atPath: cached.path) { return cached }
        guard model.storyEnvironment.readable else { return nil }
        let session = model.session
        let file = directory.appendingPathComponent(UUID().uuidString).appendingPathExtension(ending)
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
            var question = fields; question["to"] = file.path
            _ = try await model.ask(operation, question, slow: true)
            guard !closed, !Task.isCancelled, Choice.on("stories"), model.account == account, model.session == session else {
                try? FileManager.default.removeItem(at: file)
                if closed { try? FileManager.default.removeItem(at: directory) }
                return nil
            }
            guard let bytes = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize, bytes > 0 else {
                try? FileManager.default.removeItem(at: file); return nil
            }
            kept[key] = file
            return file
        } catch { try? FileManager.default.removeItem(at: file); return nil }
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
    @State private var opening = false
    @State private var openingTask: Task<Void, Never>?
    @State private var followup: Task<Void, Never>?
    @ScaledMetric(relativeTo: .caption) private var tileWidth = 72.0
    let refresh: Int
    let contacts: [RecentContact]

    private struct NotePresentation: Identifiable { let id = UUID(); let entry: NoteEntry? }
    private var visible: Bool { scene == .active && !model.hidden && model.path.isEmpty }
    private var ready: Bool { model.storyEnvironment.readable && visible && viewing == nil && note == nil && !writingPhoto }
    private var loadKey: String { "\(model.account ?? ""):\(model.session ?? 0):\(ready)" }
    private var listed: [StoryPerson] { feed.matches(model) ? feed.people : [] }
    private var me: StoryPerson? { listed.first(where: \.own) }
    private var people: [StoryPerson] {
        let shown = listed.filter { $0.own || $0.ring || $0.note != nil || feed.problems.people.contains($0.id) }
        if shown.contains(where: \.own) { return shown }
        guard let account = model.account else { return [] }
        return [StoryPerson(id: account, name: model.name.isEmpty ? "You" : model.name, up: false, seenFirst: true, own: true)] + shown
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(alignment: .bottom, spacing: 8) {
                    ForEach(StoryTile.row(people, contacts: contacts)) { tile in
                        switch tile {
                        case .updates(let person, let contact): personTile(person, contact: contact)
                        case .shortcut(let contact): RecentContactView(contact: contact, inTray: true)
                        }
                    }
                }
                .padding(.vertical, 1)
            }
            if feed.loading || opening {
                ProgressView(opening ? "Opening story…" : "Loading notes and stories…")
                    .font(.caption).controlSize(.small).accessibilityIdentifier("story.loading")
            }
            if !feed.problem.isEmpty {
                PigeonLine {
                    HStack(spacing: 8) {
                        Image(systemName: "exclamationmark.circle").foregroundStyle(Color.orange).accessibilityHidden(true)
                        Text(feed.problem).font(.footnote).fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("story.problem")
                    }.frame(maxWidth: .infinity, alignment: .leading)
                    Button { reload() } label: {
                        Text("Try again").font(.subheadline.weight(.medium))
                            .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                    }
                    .foregroundStyle(Color.pigeon)
                    .disabled(!ready).accessibilityIdentifier("story.retry")
                }
            }
        }
        .accessibilityIdentifier("story.tray")
        .buttonStyle(.plain).listRowSeparator(.hidden)
        .task(id: loadKey) {
            feed.synchronize(model)
            guard ready else { feed.cancel(); openingTask?.cancel(); return }
            while !Task.isCancelled && ready {
                await feed.refresh(model)
                do { try await Task.sleep(nanoseconds: 60_000_000_000) } catch { return }
            }
        }
        .onChange(of: refresh) { _ in reload() }
        .onDisappear { feed.cancel(); followup?.cancel(); openingTask?.cancel() }
        .sheet(item: $note, onDismiss: { reload() }) { shown in NoteSheet(entry: shown.entry, files: feed.files, refresh: { changed() }) }
        .fullScreenCover(item: $viewing, onDismiss: { reload() }) { shown in StoryViewer(presentation: shown, feed: feed, changed: { changed() }) }
        .fullScreenCover(isPresented: $writingPhoto, onDismiss: { reload() }) { StoryComposer(refresh: { changed() }) }
    }

    private func personTile(_ person: StoryPerson, contact: RecentContact?) -> some View {
        let failed = feed.problems.stories.contains(person.id) || person.own && feed.problems.own
        let action = StoryAvatarAction(person, hasContact: contact != nil, storiesUnavailable: failed || person.own && me == nil)
        return VStack(spacing: 5) {
            noteButton(person)
            ZStack(alignment: .topTrailing) {
                Button {
                    switch action {
                    case .story: open(person)
                    case .addPhoto: composePhoto()
                    case .chat: if let contact { model.path.append(.chat(contact.chat.listSpot)) }
                    case .profile: model.path.append(.person(person.id, person.name))
                    }
                } label: {
                    VStack(spacing: 3) {
                        avatar(person, contact: contact, action: action, failed: failed)
                        Text(person.own ? action == .addPhoto ? "Add story" : "Your story" : person.name.split(separator: " ").first.map(String.init) ?? person.name)
                            .font(.caption).foregroundStyle(.primary).lineLimit(1).frame(maxWidth: .infinity)
                    }
                    .contentShape(Rectangle())
                }
                .accessibilityLabel(avatarLabel(person, contact: contact, action: action))
                .accessibilityHint(failed ? "Try loading this story again." : action.hint)
                .accessibilityIdentifier(action == .addPhoto ? "story.photo.new" : "story.open." + person.id)
                .disabled(!ready || opening || person.own && me == nil && !feed.settled)
                if person.own && !person.stories.isEmpty {
                    Button { composePhoto() } label: {
                        addStoryBadge.frame(width: 44, height: 44).contentShape(Circle())
                    }
                    .offset(x: 43 - tileWidth / 2, y: 26)
                    .accessibilityLabel("Add photo to story")
                    .accessibilityIdentifier("story.photo.new").disabled(!ready || opening)
                }
            }
        }
        .frame(width: tileWidth)
    }

    private func avatar(_ person: StoryPerson, contact: RecentContact?, action: StoryAvatarAction, failed: Bool) -> some View {
        StoryAvatar(person: person, files: feed.files, size: 48)
            .padding(4)
            .overlay(Circle().stroke(person.ring ? person.cards == nil ? Color.secondary.opacity(0.35) : person.unseen ? Color.pigeon : Color.secondary.opacity(0.4) : Color.clear,
                style: StrokeStyle(lineWidth: 2, dash: person.cards == nil ? [3, 3] : [])))
            .overlay(alignment: .bottomTrailing) {
                if action == .addPhoto { addStoryBadge.accessibilityHidden(true) }
                else if let contact { PresenceBadge(contact: contact) }
            }
            .overlay(alignment: .topTrailing) {
                if failed {
                    Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.white, Color.orange)
                        .font(.system(size: 17)).background(.background, in: Circle()).accessibilityHidden(true)
                }
            }
    }

    private var addStoryBadge: some View {
        Image(systemName: "plus.circle.fill").foregroundStyle(.white, Color.pigeon)
            .font(.system(size: 22, weight: .semibold)).background(.background, in: Circle())
    }

    private func avatarLabel(_ person: StoryPerson, contact: RecentContact?, action: StoryAvatarAction) -> String {
        switch action {
        case .addPhoto: return "Add photo to story"
        case .story: return (person.own ? "Your story" : person.name + (person.unseen ? ", unread story" : ", story")) + (contact.map { ", " + $0.spoken } ?? "")
        case .chat: return person.name + (contact.map { ", " + $0.spoken } ?? "")
        case .profile: return person.name
        }
    }

    @ViewBuilder private func noteButton(_ person: StoryPerson) -> some View {
        if let entry = person.note {
            Button { showNote(entry) } label: {
                noteBubble(entry.words.isEmpty ? "View note" : entry.words)
            }
            .foregroundStyle(.primary).accessibilityLabel("\(person.own ? "Your note" : person.name + "’s note"): \(entry.words)")
            .accessibilityIdentifier("story.note." + person.id)
        } else if person.own {
            Button { note = NotePresentation(entry: nil) } label: {
                noteBubble("Share a note")
            }
            .foregroundStyle(.secondary)
            .disabled(!ready || person.cards == nil || feed.problems.own || feed.problems.notes.contains(person.id))
            .accessibilityLabel("Share a note").accessibilityIdentifier("story.note.compose")
        }
    }

    private func noteBubble(_ words: String) -> some View {
        Text(words).font(.caption2.weight(.medium)).lineLimit(2).multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true).padding(.horizontal, 6).padding(.vertical, 4)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 14))
            .overlay(alignment: .bottom) {
                RoundedRectangle(cornerRadius: 2).fill(Color(.secondarySystemBackground))
                    .frame(width: 8, height: 8).rotationEffect(.degrees(45)).offset(y: 3).accessibilityHidden(true)
            }
    }

    private func composePhoto() {
        guard ready, model.requireSending() else { return }
        writingPhoto = true
    }

    private func reload() { guard ready else { return }; Task { await feed.refresh(model, force: true) } }

    private func changed() {
        followup?.cancel()
        let origin = model.storyEnvironment
        followup = Task {
            for attempt in 0..<4 {
                if attempt > 0 { do { try await Task.sleep(nanoseconds: 4_000_000_000) } catch { return } }
                guard !Task.isCancelled, visible, origin.accepts(model.storyEnvironment) else { return }
                await feed.refreshOwn(model)
            }
        }
    }

    private func showNote(_ entry: NoteEntry) {
        guard visible, Choice.on("stories"), listed.contains(where: { $0.id == entry.person && $0.note?.id == entry.id }) else { return }
        // The note sheet resolves its own reply thread. Reading words should never wait on chat lookup.
        note = NotePresentation(entry: entry)
    }

    private func open(_ person: StoryPerson) {
        guard ready, !opening else { return }
        let origin = model.storyEnvironment
        opening = true
        openingTask = Task {
            defer { opening = false }
            let loaded = await feed.cards(for: person.id, model: model)
            guard !Task.isCancelled, visible, origin.accepts(model.storyEnvironment), note == nil, !writingPhoto else { return }
            guard let loaded else { Toast.say("Couldn’t load these notes and stories. Tap Try again."); return }
            if !loaded.stories.isEmpty {
                let group = loaded.own ? [loaded] : feed.people.filter { !$0.own && !feed.problems.stories.contains($0.id) }
                viewing = StoryPresentation(people: group, start: loaded.id)
            } else if feed.problems.stories.contains(loaded.id) {
                Toast.say("Couldn’t load this story. Tap Try again.")
            } else if loaded.own { composePhoto() }
            else { Toast.say("No story is available for \(loaded.name) right now.") }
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
        .task(id: "\(model.account ?? ""):\(person.id):\(model.session ?? 0):\(model.storyEnvironment.readable)") {
            let account = model.account, session = model.session
            image = nil
            if let file = await files.face(person.id, model: model), let loaded = await Pictures.load(file, edge: 180),
               !Task.isCancelled, model.account == account, model.session == session { image = loaded }
        }
    }
}
