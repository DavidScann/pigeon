import Foundation

/// The Rust half: one JSON question, one JSON answer. The questions are listed in `app_bridge.rs`.
enum Engine {
    struct Refused: Error { let code: String }

    private static let queue = DispatchQueue(label: "engine", qos: .userInitiated, attributes: .concurrent)

    static func ask(_ question: [String: Any]) async throws -> [String: Any] {
        guard let data = try? JSONSerialization.data(withJSONObject: question) else { throw Refused(code: "question") }
        return try await withCheckedThrowingContinuation { next in
            queue.async { next.resume(with: Result { try answer(data) }) }
        }
    }

    private static func answer(_ question: Data) throws -> [String: Any] {
        let pointer = question.withUnsafeBytes { bytes -> UnsafeMutablePointer<CChar>? in
            guard let base = bytes.bindMemory(to: UInt8.self).baseAddress else { return nil }
            return pigeon_ask(base, bytes.count)
        }
        guard let pointer else { throw Refused(code: "question") }
        defer { pigeon_free(pointer) }
        let data = Data(bytes: pointer, count: strlen(pointer))
        guard let value = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw Refused(code: "answer") }
        guard value["ok"] as? Bool == true else { throw Refused(code: value["error"] as? String ?? "answer") }
        return value
    }
}

struct Chat: Identifiable, Equatable, Hashable {
    let id: String, name: String, line: String
    let encrypted, unread, pinned, muted: Bool
    let at: Date

    init(_ row: [String: Any], me: String) {
        id = row["id"] as? String ?? ""
        name = row["name"] as? String ?? "Messenger user"
        encrypted = row["encrypted"] as? Bool ?? false
        unread = (row["unread"] as? Int ?? 0) > 0 || row["marked"] as? Bool ?? false
        pinned = row["pinned"] as? Bool ?? false
        muted = row["muted"] as? Bool ?? false
        at = Date(timeIntervalSince1970: (row["at"] as? Double ?? 0) / 1000)
        let own = row["sender"] as? String == me
        let text = Words.message(kind: row["kind"] as? String, body: row["excerpt"] as? String ?? "", unsent: row["unsent"] as? Bool ?? false)
        line = own && !text.isEmpty ? "You: " + text : text
    }
}

struct Message: Identifiable, Equatable {
    let id, sender, text: String
    let senderName, reactions, seenBy, replyName, replyText: String?
    let own, event, edited, quiet, delivered, seen: Bool
    let at: Date

    init(_ row: [String: Any], me: String) {
        id = row["id"] as? String ?? ""
        sender = row["sender"] as? String ?? ""
        senderName = row["sender_name"] as? String
        reactions = row["reactions"] as? String
        seenBy = row["seen_by"] as? String
        own = sender == me
        event = row["event"] as? Bool ?? false
        edited = row["edited"] as? Bool ?? false
        delivered = row["delivered"] as? Bool ?? false
        seen = row["seen"] as? Bool ?? false
        at = Date(timeIntervalSince1970: (row["at"] as? Double ?? 0) / 1000)
        let body = row["body"] as? String ?? "", unsent = row["unsent"] as? Bool ?? false
        text = Words.message(kind: row["kind"] as? String, body: body, unsent: unsent)
        // A line that stands for something this version cannot show.
        quiet = unsent || body.isEmpty
        let reply = row["reply"] as? [String: Any]
        replyText = reply?["excerpt"] as? String
        replyName = reply == nil ? nil : reply?["sender"] as? String == me ? "You" : reply?["name"] as? String
    }
}

enum Words {
    static func message(kind: String?, body: String, unsent: Bool) -> String {
        if unsent { return "Message unsent" }
        if !body.isEmpty { return body }
        switch kind ?? "Text" {
        case "Text": return ""
        case "Image", "Camera": return "Photo"
        case "Video": return "Video"
        case "Voice": return "Voice message"
        case "Audio": return "Audio"
        case "Document": return "File"
        case "Sticker": return "Sticker"
        case "Gif": return "GIF"
        case "Location", "LiveLocation": return "Location"
        case "Contact": return "Contact"
        case "Poll": return "Poll"
        case "Bumped": return "Brought up a message"
        case "ViewOnce", "OncePhoto", "OnceVideo", "ReplayPhoto", "ReplayVideo", "ViewedPhoto", "ViewedVideo": return "View once message"
        default: return "Attachment"
        }
    }

    /// Why a chat cannot be written in, by the engine's `send_kind`; nil when it can.
    static func closed(_ kind: Int) -> String? {
        switch kind {
        case 1, 2: return nil
        case 3: return "This is a message request. You can’t answer it in Pigeon for iPhone yet."
        case 4: return "This chat is in spam."
        case 6: return "You blocked this person."
        default: return "You can’t reply in this chat."
        }
    }
}
