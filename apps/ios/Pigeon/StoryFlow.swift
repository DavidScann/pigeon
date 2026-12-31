import Foundation

struct StoryEnvironment: Equatable {
    var enabled = false
    var online = false
    var foreground = true
    var account: String?
    var session: Int?

    var readable: Bool { enabled && online && foreground && account?.isEmpty == false && session != nil }
    func accepts(_ current: StoryEnvironment) -> Bool {
        readable && current.readable && account == current.account && session == current.session
    }
}

enum StoryRules {
    static let reactions = ["👍", "❤️", "😆", "😮", "😢", "😡", "🤗"]
    static let replyBytes = 8 * 1024
    static func validReply(_ text: String) -> Bool {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return !text.isEmpty && text.utf8.count <= replyBytes
    }
}

/// The UI names media by its Rust ID and uses the resolved direct thread only for replies.
enum StoryCommand {
    case react(story: String, emoji: String)
    case reply(story: String, thread: String, text: String, picture: String?, width: Int?, height: Int?)
    case delete(story: String)
    case photo(path: String)

    var operation: String {
        switch self { case .react: return "story_react"; case .reply: return "story_reply"; case .delete: return "delete_story"; case .photo: return "new_story_photo" }
    }
    var thread: String { if case .reply(_, let thread, _, _, _, _) = self { return thread }; return "" }
    var valid: Bool {
        switch self {
        case .react(let id, let emoji): return !id.isEmpty && StoryRules.reactions.contains(emoji)
        case .reply(let id, let thread, let text, _, _, _): return !id.isEmpty && !thread.isEmpty && StoryRules.validReply(text)
        case .delete(let id): return !id.isEmpty
        case .photo(let path): return !path.isEmpty
        }
    }
    var fields: [String: Any] {
        switch self {
        case .react(let id, let emoji): return ["story": id, "emoji": emoji]
        case .reply(let id, _, let text, let picture, let width, let height):
            var fields: [String: Any] = ["story": id, "text": text.trimmingCharacters(in: .whitespacesAndNewlines)]
            if let picture, let width, let height, !picture.isEmpty, width > 0, height > 0 {
                fields["picture"] = picture; fields["width"] = width; fields["height"] = height
            }
            return fields
        case .delete(let id): return ["story": id]
        case .photo(let path): return ["path": path]
        }
    }
}

enum StoryActions {
    typealias Ask = (String, [String: Any], String) async throws -> [String: Any]

    /// The operation is issued once. A missing acknowledgement or transport error is uncertain.
    @MainActor static func send(_ command: StoryCommand, from origin: StoryEnvironment, current: () -> StoryEnvironment, ask: Ask) async -> StoryMutation {
        guard !Task.isCancelled, command.valid, origin.accepts(current()) else { return .refused }
        do { return StoryMutation(try await ask(command.operation, command.fields, command.thread)["done"] as? Int) }
        catch { return .unknown }
    }
}
