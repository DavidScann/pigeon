import Foundation

/// An account's action before its first handover. Only values are captured; this is never journaled.
struct PendingAction: Identifiable, Equatable {
    enum Route: Equatable { case plain, encrypted, unavailable }
    struct RouteStamp: Equatable {
        let route: Route
        /// Changes whenever the cached routing or permission facts for this chat change.
        let revision: Int
    }
    enum Payload: Equatable {
        case reaction(message: String, emoji: String)
        case edit(message: String, text: String)
        case unsend(message: String)
        case bump(message: String)
        case sticker(Int, reply: String?)
        case copiedSticker(source: String, message: String, reply: String?)
        case location(latitude: Double, longitude: Double, reply: String?)
    }

    let id: UUID
    let thread: String
    let route: Route
    let at: Date
    let payload: Payload
    let rowID: UUID?
    let failed: String
    let order: Int
    /// Actions held offline keep Android's one-at-a-time outcome ordering after reconnecting.
    var waited: Bool

    var message: String? {
        switch payload {
        case .reaction(let message, _), .edit(let message, _), .unsend(let message), .bump(let message): return message
        default: return nil
        }
    }
    var title: String {
        switch payload {
        case .reaction: return "Reaction"
        case .edit: return "Edit"
        case .unsend: return "Unsend"
        case .bump: return "Bump"
        case .sticker, .copiedSticker: return "Sticker"
        case .location: return "Location"
        }
    }
    var operation: String {
        switch payload {
        case .reaction: return "react"
        case .edit: return "edit"
        case .unsend: return "unsend"
        case .bump: return "bump"
        case .sticker: return "listed_sticker"
        case .copiedSticker: return "copy_sticker"
        case .location: return "location"
        }
    }
    var fields: [String: Any?] {
        switch payload {
        case .reaction(let message, let emoji): return ["message": message, "emoji": emoji]
        case .edit(let message, let text): return ["message": message, "text": text]
        case .unsend(let message), .bump(let message): return ["message": message]
        case .sticker(let sticker, let reply): return ["sticker": sticker, "reply": reply]
        case .copiedSticker(let source, let message, let reply): return ["source": source, "message": message, "reply": reply]
        case .location(let latitude, let longitude, let reply): return ["latitude": latitude, "longitude": longitude, "reply": reply]
        }
    }
    func fits(_ route: Route) -> Bool {
        guard route != .unavailable else { return false }
        switch payload {
        case .sticker, .copiedSticker: return route == .plain
        case .location, .bump: return route == .encrypted
        default: return true
        }
    }
}
