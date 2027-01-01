import SwiftUI

/// Finds people: the saved ones at once, then those Messenger knows.
@MainActor final class Finder: ObservableObject {
    @Published private(set) var near: [Person] = []
    @Published private(set) var far: [Person] = []
    @Published private(set) var note = ""
    /// The server's search the people in `far` came from.
    private(set) var search: Int?
    private(set) var matches = Set<String>()
    /// The people written with lately, and everyone saved here.
    private var offered: [Person] = [], known: [Person] = []

    func open(_ model: Model, members: Bool) async {
        let found = (try? await model.ask("suggested", ["members": members, "limit": 30]))?.rows("people").map(Person.init) ?? []
        let saved = (try? await model.ask("saved_people"))?.rows("people").map(Person.init) ?? []
        var ids: Set<String> = [model.account ?? ""]
        offered = found.filter { ids.insert($0.id).inserted }
        known = offered + saved.filter { ids.insert($0.id).inserted }
        near = offered
        note = near.isEmpty ? "Type a name to find people." : ""
    }

    func look(_ text: String, _ model: Model) async {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        matches = []
        (far, search) = ([], nil)
        guard !words.isEmpty else { near = offered; note = near.isEmpty ? "Type a name to find people." : ""; return }
        near = known.filter { $0.name.localizedStandardContains(words) }
        guard model.online else { note = "Offline. Showing chats saved on this phone."; return }
        note = "Searching…"
        try? await Task.sleep(nanoseconds: 350_000_000)
        guard !Task.isCancelled else { return }
        guard let number = (try? await model.ask("find_people", ["query": words]))?["search"] as? Int else { note = "Could not search for more people. Check the connection and try again."; return }
        for _ in 0..<100 {
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else { return }
            guard let found = try? await model.ask("found_people", ["search": number]) else { break }
            switch found.text("state") {
            case "pending": continue
            case "done":
                let ids = Set(near.map(\.id))
                matches = Set(found.rows("people").map { $0.text("id") })
                far = found.rows("people").map(Person.init).filter { !ids.contains($0.id) && $0.id != model.account }
                search = number
                note = near.isEmpty && far.isEmpty ? "No people found" : ""
                return
            default: break
            }
            break
        }
        note = "Could not search for more people. Check the connection and try again."
    }
}

struct PersonRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let person: Person
    var mark: Bool?

    var body: some View {
        HStack(spacing: 10) {
            Face(person: person.id, name: person.name, size: 40, dot: true)
            VStack(alignment: .leading, spacing: 1) {
                Text(person.name).foregroundStyle(Color.primary).lineLimit(typeSize >= .xxLarge ? nil : 1)
                if !person.context.isEmpty { Text(person.context).font(.caption).foregroundStyle(.secondary).lineLimit(typeSize >= .xxLarge ? 3 : 1) }
            }
            Spacer(minLength: 0)
            if let mark { Image(systemName: mark ? "checkmark.circle.fill" : "circle").font(.title3).foregroundStyle(mark ? Color.pigeon : .secondary) }
        }
        .frame(minHeight: 44)
        .contentShape(Rectangle())
    }
}

struct NewMessage: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @StateObject private var finder = Finder()
    @State private var query = ""
    @State private var asked: Question?
    @State private var grouping = false
    @State private var busy = false
    @State private var openingLink: (link: IncomingLink, generation: Int)?

    let recipient: Person?

    init(recipient: Person? = nil) {
        self.recipient = recipient
        _query = State(initialValue: recipient?.name ?? "")
    }

    private var link: IncomingLink? { IncomingLink.typed(query) }
    private var typingLink: Bool { link != nil || query.contains("/") }

    var body: some View {
        NavigationStack {
            List {
                if let recipient {
                    Section("Message") {
                        Button { choose(recipient) } label: { PersonRow(person: recipient) }
                            .pigeonPhotoRow(vertical: 4)
                            .disabled(finder.search == nil || !finder.matches.contains(recipient.id))
                        if finder.search != nil && !finder.matches.contains(recipient.id) {
                            Text("This person wasn’t in the results. Try another spelling of their name.").font(.footnote)
                        }
                    }
                } else {
                    if query.isEmpty { Button { grouping = true } label: { Label("New group", systemImage: "person.2.fill") }.tint(.primary) }
                    if typingLink {
                        Button("Open link") {
                            guard let link else { Toast.say("This isn’t a Messenger link."); return }
                            guard !model.hidden, !model.accountBusy, model.account != nil else { return }
                            if link.destination == .place(.compose) { query = "" }
                            else { openingLink = (link, model.accountGeneration); dismiss() }
                        }
                    }
                    if !finder.near.isEmpty {
                        Section {
                            ForEach(finder.near) { person in personButton(person) }
                        } header: { if query.isEmpty { Text("Suggested") } }
                    }
                    if !finder.far.isEmpty {
                        Section("More people") { ForEach(finder.far) { person in personButton(person) } }
                    }
                }
                if !finder.note.isEmpty { Text(finder.note).font(.footnote).foregroundStyle(.secondary).listRowSeparator(.hidden) }
            }
            .pigeonList().disabled(busy)
            .overlay { if busy { ProgressView("Starting the chat…").padding(20).background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14)) } }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search")
            .navigationTitle("New message").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .asking($asked)
            .navigationDestination(isPresented: $grouping) {
                PeopleChooser(title: "New group", button: "Create", chosen: [], without: []) { people in
                    let made = await Groups.create(model, people)
                    if made { dismiss() }
                    return made
                }
            }
        }
        .task { if recipient == nil { await finder.open(model, members: false) } }
        .task(id: query) { await finder.look(typingLink ? "" : query, model) }
        .onDisappear {
            // Present an invite only after the typed-link sheet has closed.
            guard let pending = openingLink else { return }
            openingLink = nil
            guard model.isCurrentAccount(pending.generation), !model.hidden else { return }
            model.follow(pending.link)
        }
    }

    private func personButton(_ person: Person) -> some View {
        Button { choose(person) } label: { PersonRow(person: person) }
            .pigeonPhotoRow(vertical: 4)
    }

    private func choose(_ person: Person) {
        let generation = model.accountGeneration
        busy = true
        Task {
            defer { busy = false }
            var thread = person.thread
            if thread == nil { thread = (try? await model.ask("chat_with", ["person": person.id]))?.words("thread") }
            guard model.isCurrentAccount(generation), !model.hidden else { return }
            if let thread, let spot = await model.spot(thread), model.isCurrentAccount(generation) { dismiss(); model.show(spot); return }
            guard model.isCurrentAccount(generation), let search = finder.search, finder.matches.contains(person.id) else { Toast.say(model.online ? "Search for this person by name to start a chat." : "You are offline. Nothing was sent."); return }
            asked = Question(title: "Start a chat with \(person.name)?", text: "This creates the chat on Messenger. No message is sent.", button: "Start chat") { if model.isCurrentAccount(generation) && !model.hidden { await start(person, search) } }
        }
    }

    private func start(_ person: Person, _ search: Int) async {
        let generation = model.accountGeneration
        busy = true
        defer { busy = false }
        guard let request = (try? await model.ask("new_chat", ["search": search, "person": person.id]))?["request"] as? Int else {
            Toast.say("Could not start the chat. Nothing was sent. Search again to retry.")
            return
        }
        for _ in 0..<120 {
            try? await Task.sleep(nanoseconds: 350_000_000)
            guard model.isCurrentAccount(generation), !Task.isCancelled else { return }
            let state = (try? await model.ask("new_chat_state", ["request": request]))?.text("state") ?? "absent"
            if state == "queued" || state == "sent" { continue }
            if state == "failed" { Toast.say("The chat could not be created."); return }
            for _ in 0..<12 {
                guard model.isCurrentAccount(generation), !Task.isCancelled else { return }
                if let thread = (try? await model.ask("chat_with", ["person": person.id]))?.words("thread"), let spot = await model.spot(thread) {
                    dismiss()
                    model.show(spot)
                    return
                }
                try? await Task.sleep(nanoseconds: 500_000_000)
            }
            break
        }
        Toast.say("The chat has not appeared yet. It may still show up in Chats. Nothing will be sent again.")
    }
}

/// Chooses several people, in a sheet of its own.
struct PeoplePicker: View {
    @Environment(\.dismiss) private var dismiss
    let title, button: String
    var chosen: [Person] = []
    var without: Set<String> = []
    let done: ([Person]) async -> Bool

    var body: some View {
        NavigationStack {
            PeopleChooser(title: title, button: button, chosen: chosen, without: without) { people in
                let made = await done(people)
                if made { dismiss() }
                return made
            }
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
    }
}

private struct PeopleChooser: View {
    @EnvironmentObject private var model: Model
    @StateObject private var finder = Finder()
    let title, button: String
    @State var chosen: [Person]
    let without: Set<String>
    let done: ([Person]) async -> Bool
    @State private var query = ""
    @State private var busy = false

    var body: some View {
        List {
            if !chosen.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 10) {
                        ForEach(chosen) { person in
                            Button { toggle(person) } label: {
                                VStack(spacing: 3) {
                                    Face(person: person.id, name: person.name, size: 46).overlay(alignment: .topTrailing) { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                                    Text(person.name.split(separator: " ").first.map(String.init) ?? "").font(.caption).lineLimit(1)
                                }
                            }
                            .buttonStyle(.plain).accessibilityLabel("Remove \(person.name)")
                        }
                    }
                }
                .pigeonPhotoRow()
            }
            ForEach(finder.near + finder.far) { person in
                if !without.contains(person.id) {
                    Button { toggle(person) } label: { PersonRow(person: person, mark: chosen.contains { $0.id == person.id }) }
                        .pigeonPhotoRow(vertical: 4)
                        .accessibilityAddTraits(chosen.contains { $0.id == person.id } ? .isSelected : [])
                }
            }
            if !finder.note.isEmpty { Text(finder.note).font(.footnote).foregroundStyle(.secondary).listRowSeparator(.hidden) }
        }
        .pigeonList().disabled(busy)
        .overlay { if busy { ProgressView() } }
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search")
        .navigationTitle(title).navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button(button) { busy = true; Task { _ = await done(chosen); busy = false } }.disabled(busy || chosen.isEmpty)
            }
        }
        .task { await finder.open(model, members: true) }
        .task(id: query) { await finder.look(query, model) }
    }

    private func toggle(_ person: Person) {
        if let at = chosen.firstIndex(where: { $0.id == person.id }) { chosen.remove(at: at) } else if chosen.count < 50 { chosen.append(person); query = "" }
        else { Toast.say("No more people can be picked.") }
    }
}

/// The question before joining a group by its link. Opening the link alone sends nothing.
struct JoinView: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    let invite: Invite
    @State private var busy = false
    @State private var said = ""
    @State private var over = false
    @State private var generation: Int?
    @State private var joining: Task<Void, Never>?

    private var current: Bool {
        guard let generation else { return false }
        return model.isCurrentAccount(generation) && !model.hidden && !Task.isCancelled
    }

    var body: some View {
        PigeonPrompt {
            Image(systemName: "person.2.fill").font(.largeTitle).foregroundStyle(Color.pigeon).accessibilityHidden(true)
            Text("Join group chat?").font(.title3.bold()).accessibilityAddTraits(.isHeader)
            Text("If you join, you and other members will be able to make group calls and may see info like Active Status and when messages have been seen.\n\nThe group’s members will see that you joined. Its name can’t be shown before you join.")
                .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
            if !said.isEmpty { Text(said).font(.subheadline).multilineTextAlignment(.center) }
            if busy { ProgressView("Joining chat…") } else if !over {
                Button("Join group chat") {
                    guard current, joining == nil else { return }
                    joining = Task { await join() }
                }.buttonStyle(.borderedProminent).controlSize(.large).buttonBorderShape(.capsule).tint(Color.pigeon).disabled(!current)
            }
            Button { joining?.cancel(); dismiss() } label: { Text("Cancel").frame(minHeight: 44) }
        }
        .presentationDetents([.medium, .large])
        .task { await showJoined() }
        .onChange(of: model.hidden) { if $0 { joining?.cancel(); dismiss() } }
        .onChange(of: model.accountGeneration) { _ in joining?.cancel(); dismiss() }
        .onDisappear { joining?.cancel(); joining = nil }
    }

    private func showJoined() async {
        if generation == nil { generation = model.accountGeneration }
        guard current else { return }
        let thread = (try? await model.ask("joined", ["hash": invite.id]))?.words("thread")
        guard current, !busy, !over, let thread else { return }
        let spot = await model.spot(thread)
        guard current, !busy, !over, let spot else { return }
        dismiss()
        model.show(spot)
    }

    private func join() async {
        defer { joining = nil }
        guard current, !busy, !over else { return }
        guard model.online else { said = "Nothing was sent. You are offline."; return }
        guard model.requireSending() else { return }
        (busy, over, said) = (true, true, "")
        defer { busy = false }
        let request = (try? await model.ask("join", ["hash": invite.id]))?["request"] as? Int
        guard current else { return }
        guard let request else {
            said = "Not confirmed. You may or may not have joined. It will not be sent again; check your chats before opening the link again."
            return
        }
        for _ in 0..<200 {
            do { try await Task.sleep(nanoseconds: 300_000_000) } catch { return }
            guard current else { return }
            let state = (try? await model.ask("join_state", ["request": request]))?.text("state") ?? "absent"
            guard current else { return }
            if state == "queued" || state == "sent" { continue }
            if state.hasPrefix("done:") {
                await model.reload()
                guard current else { return }
                let spot = await model.spot(String(state.dropFirst(5)))
                guard current else { return }
                if let spot { dismiss(); model.show(spot) }
                else { said = "Joined. The group will appear in Chats when it is saved on this phone." }
                return
            }
            said = state == "failed" ? "Couldn’t join group" : "Not confirmed. You may or may not have joined. It will not be sent again; check your chats before opening the link again."
            return
        }
        said = "Not confirmed. You may or may not have joined. It will not be sent again; check your chats before opening the link again."
    }
}

/// Sends the card of someone saved here to a plain chat.
struct ShareContact: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    let spot: Spot
    @State private var people: [Person]?
    @State private var query = ""
    @State private var asked: Question?

    var body: some View {
        NavigationStack {
            List((people ?? []).filter { query.isEmpty || $0.name.localizedStandardContains(query) }) { person in
                Button {
                    guard let id = Int(person.id) else { return }
                    asked = Question(title: "Share contact", text: "Send \(person.name)’s contact to \(spot.name)? Everyone in the chat can see it. It is not end-to-end encrypted.", button: "Send") {
                        dismiss()
                        await model.change("share_contact", ["person": id], in: spot.id, done: "Sent")
                    }
                } label: { PersonRow(person: person) }
                .pigeonPhotoRow(vertical: 4)
            }
            .pigeonList()
            .overlay { if people == nil { ProgressView() } else if people?.isEmpty == true { Text("No people found").foregroundStyle(.secondary) } }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search")
            .navigationTitle("Share contact").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .asking($asked)
        }
        .task { people = ((try? await model.ask("saved_people"))?.rows("people") ?? []).map(Person.init).filter { $0.id != model.account } }
    }
}
