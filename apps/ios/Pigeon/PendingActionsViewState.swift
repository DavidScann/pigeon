import Foundation

/// A sheet or a cancellation belongs to the outbox that was on screen when it began.
struct PendingActionsViewScope: Identifiable, Equatable {
    let id = UUID()
    let generation: Int
    let context: UUID

    func allows(generation: Int, context: UUID, signedIn: Bool, switching: Bool, hidden: Bool) -> Bool {
        self.generation == generation && self.context == context && signedIn && !switching && !hidden
    }
}

enum PendingActionsViewState {
    struct Group: Identifiable {
        let id: String
        var actions: [PendingAction]
    }

    static let lifetime = "Kept in memory for up to 24 hours. Quitting Pigeon or changing accounts clears these actions. You can cancel until sending starts."

    /// Sticker and location actions already have their own outgoing rows in a chat.
    static func changes(_ actions: [PendingAction]) -> [PendingAction] { actions.filter { $0.rowID == nil } }

    /// Keep every chat, including ones that are no longer available in the chat list.
    static func groups(_ actions: [PendingAction]) -> [Group] {
        var result: [Group] = []
        for action in actions.sorted(by: { $0.order < $1.order }) {
            if let index = result.firstIndex(where: { $0.id == action.thread }) { result[index].actions.append(action) }
            else { result.append(Group(id: action.thread, actions: [action])) }
        }
        return result
    }

    static func label(_ action: PendingAction) -> String {
        if case .reaction(_, let emoji) = action.payload { return emoji.isEmpty ? "Reaction removal" : "\(emoji) reaction" }
        return action.title
    }

    static func detail(_ action: PendingAction) -> String {
        switch action.payload {
        case .reaction(_, let emoji): return emoji.isEmpty ? "Remove your reaction from the message." : "Add your reaction to the message."
        case .edit(_, let text): return text
        case .unsend: return "Unsend the message for everyone."
        case .bump: return "Bring the message back to the end of the chat."
        case .sticker, .copiedSticker: return "Send a sticker."
        case .location: return "Share the location you chose."
        }
    }

    static func icon(_ action: PendingAction) -> String {
        switch action.payload {
        case .reaction, .sticker, .copiedSticker: return "face.smiling"
        case .edit: return "pencil"
        case .unsend: return "arrow.uturn.backward"
        case .bump: return "arrow.up.message"
        case .location: return "location"
        }
    }

    static func status(sendingAllowed: Bool) -> String { sendingAllowed ? "Waiting to send" : "Paused · sending is off" }
}
