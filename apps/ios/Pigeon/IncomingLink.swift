import Foundation

/// The literal forms Android's IncomingLink accepts. Parsing never decodes, normalizes,
/// or reads query/fragment fields; even the browser address is rebuilt from validated parts.
struct IncomingLink: Equatable, Sendable {
    static let maxLength = 2_048

    enum Place: Equatable, Sendable { case chats, compose, requests, settings }
    enum Destination: Equatable, Sendable {
        case thread(String), username(String), invite(String), place(Place), web
    }

    let destination: Destination
    let web: URL

    private init?(_ destination: Destination, web: String) {
        guard let url = URL(string: web) else { return nil }
        self.destination = destination
        self.web = url
    }

    static func parse(_ text: String?) -> IncomingLink? {
        guard let text, text.utf16.count <= maxLength else { return nil }
        let bytes = Array(text.utf8)
        guard let colon = bytes.indices.first(where: {
            bytes[$0] == 58 && $0 + 2 < bytes.count && bytes[$0 + 1] == 47 && bytes[$0 + 2] == 47
        }) else { return nil }
        let scheme = String(decoding: bytes[..<colon], as: UTF8.self)
        var path = colon + 3
        while path < bytes.count && ![47, 63, 35].contains(bytes[path]) { path += 1 }
        var end = path
        while end < bytes.count && bytes[end] != 63 && bytes[end] != 35 { end += 1 }
        let host = String(decoding: bytes[(colon + 3)..<path], as: UTF8.self)
        let rest = String(decoding: bytes[path..<end], as: UTF8.self)
        guard rest.utf8.allSatisfy({ $0 < 128 }) else { return nil }
        let messenger = scheme == "fb-messenger" || scheme == "fb-messenger-sametask"
        let webScheme = scheme == "https" || scheme == "http"
        let shortHost = host == "m.me" || host == "www.m.me"
        let messengerHost = host == "messenger.com" || host == "www.messenger.com"
        let facebookHost = ["facebook.com", "www.facebook.com", "m.facebook.com"].contains(host)
        let bare = rest.isEmpty || rest == "/"

        if messenger && bare {
            let place: Place
            switch host {
            case "", "threads": place = .chats
            case "compose": place = .compose
            case "messagerequests": place = .requests
            case "settings": place = .settings
            default: return nil
            }
            return IncomingLink(.place(place), web: "https://www.facebook.com/messages/")
        }
        if webScheme && (messengerHost && (bare || rest == "/t" || rest == "/t/")
            || facebookHost && ["/messages", "/messages/", "/messages/t", "/messages/t/"].contains(rest)) {
            return IncomingLink(.place(.chats), web: "https://www.facebook.com/messages/")
        }

        let prefix: String, web: String
        if messenger {
            guard ["user", "user-thread", "thread", "groupthreadfbid"].contains(host) else { return nil }
            prefix = "/"
            web = "https://www.facebook.com/messages/t/"
        } else {
            guard webScheme else { return nil }
            if shortHost { prefix = "/"; web = "https://m.me/" }
            else if messengerHost { prefix = "/t/"; web = "https://www.messenger.com/t/" }
            else if facebookHost { prefix = "/messages/t/"; web = "https://www.facebook.com/messages/t/" }
            else { return nil }
        }

        if webScheme && (shortHost || messengerHost) && rest.hasPrefix("/j/") {
            let hash = withoutTrailingSlash(String(rest.dropFirst(3)))
            guard (4...64).contains(hash.utf8.count), hash.utf8.allSatisfy({ letter($0) || digit($0) || $0 == 45 || $0 == 95 }) else { return nil }
            return IncomingLink(.invite(hash), web: (shortHost ? "https://m.me/j/" : "https://www.messenger.com/j/") + hash)
        }
        guard rest.hasPrefix(prefix) else { return nil }
        let name = withoutTrailingSlash(String(rest.dropFirst(prefix.count)))
        if !name.isEmpty && name.utf8.count <= 20 && name.utf8.allSatisfy(digit) {
            return IncomingLink(.thread(name), web: web + name)
        }
        guard !name.isEmpty, name.utf8.count <= 64, name.first != ".",
              name.utf8.contains(where: letter), name.utf8.allSatisfy({ letter($0) || digit($0) || $0 == 46 }) else { return nil }
        return IncomingLink(webScheme && shortHost ? .username(name) : .web, web: web + name)
    }

    /// A pasted link may omit its web scheme. Keep the original spelling for strict parsing.
    static func typed(_ text: String) -> IncomingLink? {
        guard text.utf16.count <= maxLength else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return parse(trimmed) ?? parse("https://" + trimmed)
    }

    private static func withoutTrailingSlash(_ text: String) -> String { text.hasSuffix("/") ? String(text.dropLast()) : text }
    private static func letter(_ byte: UInt8) -> Bool { (65...90).contains(byte) || (97...122).contains(byte) }
    private static func digit(_ byte: UInt8) -> Bool { (48...57).contains(byte) }
}
