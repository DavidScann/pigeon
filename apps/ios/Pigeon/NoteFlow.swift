import Foundation
import CoreFoundation
#if canImport(Combine)
import Combine
protocol NoteObservable: ObservableObject {}
#else
protocol NoteObservable: AnyObject {}
#endif

/// The note API counts UTF-16 units, as Android's LengthFilter does. Keep whole graphemes when
/// clipping a paste, so neither a surrogate pair nor an emoji sequence is cut in half.
enum NoteRules {
    static let limit = 60
    static let replyLimit = 2_000

    static func clipped(_ text: String, to limit: Int = limit) -> String {
        var units = 0
        return String(text.prefix { character in
            let next = character.utf16.count
            guard units + next <= limit else { return false }
            units += next
            return true
        })
    }

    static func trimmed(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    static func valid(_ text: String, withSong: Bool = false) -> Bool {
        let text = trimmed(text)
        return (!text.isEmpty || withSong) && text.utf16.count <= limit && !text.unicodeScalars.contains {
            $0.properties.generalCategory == .control && $0 != "\n"
        }
    }

    static func validReply(_ text: String) -> Bool {
        let text = trimmed(text)
        return !text.isEmpty && text.utf16.count <= replyLimit && text.utf8.count <= 8 * 1_024
    }
}

enum NoteAudience: String, CaseIterable, Identifiable {
    case contacts = "CONTACTS", friends = "FRIENDS", anyone = "PUBLIC", custom = "CUSTOM"
    var id: String { rawValue }
    var name: String {
        switch self {
        case .contacts: return "Messenger contacts"
        case .friends: return "Friends"
        case .anyone: return "Anyone"
        case .custom: return "Custom"
        }
    }
    var about: String {
        switch self {
        case .contacts: return "People you’re connected to on Messenger can see your note for 24 hours."
        case .friends: return "Your Facebook friends can see your note for 24 hours."
        case .anyone: return "Anyone can see your note for 24 hours."
        case .custom: return "Uses the custom audience already saved in Messenger for 24 hours."
        }
    }
}

/// A copy of the information the Stories tray supplies, including a musical note's start time.
struct NoteTarget: Equatable {
    let id: String
    let person: String
    let name: String
    let text: String
    let title: String
    let artist: String
    let at: Date
    let answer: Bool
    var thread: String?
    var seen = false
    var from: Int? = nil

    func own(_ account: String?) -> Bool { account != nil && account == person }
    func expired(at now: Date) -> Bool { at.timeIntervalSince1970 > 0 && now >= at.addingTimeInterval(86_400) }
}

extension NoteTarget {
    init(_ entry: NoteEntry) {
        self.init(id: entry.storyID, person: entry.person, name: entry.name, text: entry.text,
                  title: entry.title, artist: entry.artist, at: entry.at, answer: entry.answer,
                  thread: entry.thread, seen: entry.parts.count == 10 && entry.parts[3] == "1",
                  from: entry.from.flatMap { (0...Int(UInt32.max)).contains($0) ? $0 : nil })
    }
}

struct NoteEnvironment: Equatable {
    var enabled = false
    var online = false
    var account: String?
    var session: Int?
    var shareActivity = true
    var foreground = true
    var sendingAllowed = false
    var generation = 0
    var sparing = true
    var callActive = false
    var otherAudio = false

    var readable: Bool { enabled && account?.isEmpty == false && online && foreground && session != nil }
    func sameAccount(as other: NoteEnvironment) -> Bool {
        enabled && account == other.account && session == other.session && generation == other.generation
    }
}

enum NoteAction: Equatable { case share, delete, reply }
enum NoteOutcome: Equatable {
    case done, failed, unknown
    init(_ row: [String: Any]) {
        // These operations return their settled result directly, unlike chat management requests.
        guard let number = row["done"] as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { self = .unknown; return }
        switch row["done"] as? Int {
        case 0: self = .done
        case 1: self = .failed
        default: self = .unknown
        }
    }
}

struct NoteState {
    var composing: Bool
    var text = ""
    var song: SongSelection?
    var reply = ""
    var audience: NoteAudience?
    var usualAudience: NoteAudience?
    var audienceLoading = false
    var audienceError: String?
    var message: String?
    var busy: NoteAction?
    var unconfirmed: NoteAction?
    var completed: NoteAction?
    var thread: String?
    var findingThread = false
    var threadChecked = false
    var threadError: String?

    var choices: [NoteAudience] { [.contacts, .friends, .anyone] + (usualAudience == .custom ? [.custom] : []) }
    var remaining: Int { NoteRules.limit - text.utf16.count }
    var mutable: Bool { busy == nil && unconfirmed == nil && completed == nil }
}

/// Runs one explicit action at a time. There is deliberately no mutation retry: an unknown result
/// can already have reached Messenger. Account/session and opt-in are checked after every await.
@MainActor final class NoteController: NoteObservable {
    typealias Bridge = (_ operation: String, _ fields: [String: Any], _ thread: String) async throws -> [String: Any]
    #if canImport(Combine)
    @Published private(set) var state: NoteState
    #else
    private(set) var state: NoteState
    #endif
    let target: NoteTarget?
    private var environment: () -> NoteEnvironment = { NoteEnvironment() }
    private var ask: Bridge = { _, _, _ in throw NoteUnavailable() }
    private var now: () -> Date
    private var audienceChoice = 0
    private var configured = false
    private var initialAccount: String?
    private var initialGeneration = 0
    private var seenAttempted = false
    private var closed = false

    init(target: NoteTarget?, now: @escaping () -> Date = Date.init) {
        self.target = target
        self.now = now
        state = NoteState(composing: target == nil, thread: target?.thread)
    }

    func configure(environment: @escaping () -> NoteEnvironment, ask: @escaping Bridge) {
        if !configured { initialAccount = environment().account; initialGeneration = environment().generation; configured = true }
        self.environment = environment
        self.ask = ask
    }

    private var connected: Bool { !closed && environment().readable && environment().account == initialAccount && environment().generation == initialGeneration }
    var canShare: Bool {
        connected && environment().sendingAllowed && state.composing && state.mutable && state.audience != nil
            && (state.song == nil || state.song?.valid == true) && NoteRules.valid(state.text, withSong: state.song != nil)
    }
    var canDelete: Bool { connected && environment().sendingAllowed && state.mutable && target?.own(environment().account) == true && target?.id.isEmpty == false }
    var canReply: Bool {
        connected && environment().sendingAllowed && state.mutable && target?.own(environment().account) == false
            && target?.answer == true && target?.id.isEmpty == false && target?.expired(at: now()) == false
            && state.thread?.isEmpty == false && NoteRules.validReply(state.reply)
    }

    func text(_ text: String) { guard state.mutable else { return }; state.text = NoteRules.clipped(text); state.message = nil }
    func select(_ song: SongSelection) {
        guard connected, state.composing, state.mutable, song.valid else { return }
        state.song = song
        state.message = nil
    }
    func removeSong() { guard state.mutable else { return }; state.song = nil }
    func close() { closed = true }
    func reply(_ text: String) { guard state.mutable else { return }; state.reply = NoteRules.clipped(text, to: NoteRules.replyLimit); state.message = nil }
    func choose(_ audience: NoteAudience) {
        guard state.mutable, state.audience != nil, state.choices.contains(audience) else { return }
        audienceChoice += 1
        state.audience = audience
    }

    func compose() {
        guard state.mutable, target?.own(environment().account) == true else { return }
        state.composing = true
        state.message = nil
    }

    func showNote() {
        guard state.mutable, target != nil else { return }
        state.composing = false
        state.message = nil
    }

    func prepare() async {
        guard connected else { return }
        if state.composing { await loadAudience() }
        else { await markSeen(); await findThread() }
    }

    func loadAudience() async {
        let context = environment()
        guard connected, !state.audienceLoading, state.mutable else { return }
        let choice = audienceChoice
        let selectedManually = state.audience != nil && state.audience != state.usualAudience
        state.audienceLoading = true
        state.audienceError = nil
        defer { state.audienceLoading = false }
        do {
            let row = try await ask("note_audience", [:], "")
            guard contextIsCurrent(context), !Task.isCancelled else { return }
            guard let code = row["audience"] as? String, let audience = NoteAudience(rawValue: code) else { throw NoteUnavailable() }
            state.usualAudience = audience
            if state.audience == nil || !selectedManually && choice == audienceChoice { state.audience = audience }
            // An earlier custom audience cannot be submitted after the server withdraws it.
            if state.audience == .custom && audience != .custom { state.audience = audience }
        } catch {
            guard contextIsCurrent(context), !Task.isCancelled else { return }
            state.audienceError = "Couldn’t load who can see your note. Try again when you’re connected."
        }
    }

    func findThread() async {
        let context = environment()
        guard connected, !state.findingThread, let target, !target.own(context.account), !target.person.isEmpty,
              state.thread == nil, !state.threadChecked else { return }
        state.findingThread = true
        state.threadError = nil
        defer { state.findingThread = false }
        do {
            let row = try await ask("chat_with", ["person": target.person], "")
            guard contextIsCurrent(context), !Task.isCancelled else { return }
            state.thread = (row["thread"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            state.threadChecked = true
        } catch {
            guard contextIsCurrent(context), !Task.isCancelled else { return }
            state.threadError = "Couldn’t find your chat. Try again when you’re connected."
        }
    }

    private func markSeen() async {
        let context = environment()
        guard connected, context.sendingAllowed, context.shareActivity, !seenAttempted, let target, !target.seen,
              !target.own(context.account), !target.id.isEmpty, !target.expired(at: now()) else { return }
        seenAttempted = true
        guard (try? await ask("activity", ["share": true], "")) != nil,
              contextIsCurrent(context), environment().online, environment().sendingAllowed, environment().shareActivity, !Task.isCancelled else { return }
        _ = try? await ask("story_seen", ["story": target.id], "")
    }

    func share() async {
        guard canShare, let audience = state.audience else { return }
        var fields: [String: Any] = ["text": NoteRules.trimmed(state.text), "audience": audience.rawValue]
        if let song = state.song { fields["song"] = song.track.id; fields["from"] = song.from }
        await perform(.share, operation: "new_note", fields: fields)
    }

    func delete() async {
        guard canDelete, let target else { return }
        await perform(.delete, operation: "delete_story", fields: ["story": target.id])
    }

    func sendReply() async {
        guard canReply, let target, let thread = state.thread else { return }
        await perform(.reply, operation: "story_reply", fields: ["story": target.id, "text": NoteRules.trimmed(state.reply)], thread: thread)
    }

    private func perform(_ action: NoteAction, operation: String, fields: [String: Any], thread: String = "") async {
        let context = environment()
        guard connected, environment().sendingAllowed, state.mutable, !Task.isCancelled else { return }
        state.busy = action
        state.message = nil
        defer { state.busy = nil }
        let outcome: NoteOutcome
        do { outcome = NoteOutcome(try await ask(operation, fields, thread)) }
        catch { outcome = .unknown }
        guard !closed, environment().account == initialAccount, environment().generation == initialGeneration, environment().enabled else { return }
        // A new session must reconcile the old one's result before this sheet can submit again.
        switch contextIsCurrent(context) ? outcome : .unknown {
        case .done: state.completed = action
        case .failed:
            switch action {
            case .share: state.message = "Couldn’t share your note. Your words are still here."
            case .delete: state.message = "Couldn’t delete your note. Try again when you’re connected."
            case .reply: state.message = "Couldn’t send your reply. Your words are still here."
            }
        case .unknown:
            state.unconfirmed = action
            switch action {
            case .share: state.message = "Couldn’t confirm that your note was shared. Check your notes before sharing again."
            case .delete: state.message = "Couldn’t confirm that your note was deleted. Refresh your notes to check."
            case .reply: state.message = "Couldn’t confirm that your reply was sent. Check your chat before sending again."
            }
        }
    }

    private func contextIsCurrent(_ context: NoteEnvironment) -> Bool { connected && environment().sameAccount(as: context) }
    private struct NoteUnavailable: Error {}
}
