import Foundation

struct AccountSummary: Identifiable, Equatable {
    let id: String
    let name: String
    var title: String { name.isEmpty ? "Account " + id : name }
}

/// One Keychain value contains the selection and every account's credentials. Replacing it is
/// atomic: a failed save cannot leave a login associated with another account's encryption key.
@MainActor final class AccountStore {
    struct Entry: Codable, Equatable, Identifiable {
        let id: String
        var name: String
        var cookies: String
        var chatKey: String?

        var title: String { name.isEmpty ? "Account " + id : name }
    }

    private struct Book: Codable {
        var version = 1
        var selected: String?
        var entries: [Entry] = []
    }

    struct Storage {
        let read: () throws -> Data?
        let write: (Data) throws -> Void
    }

    enum Failure: Error { case unreadable, invalid, missing }
    private let storage: Storage

    init(storage: Storage) { self.storage = storage }

    var all: [Entry] { get throws { try read().entries } }
    var selected: Entry? {
        get throws {
            let book = try read()
            return book.entries.first { $0.id == book.selected }
        }
    }

    func entry(_ id: String) throws -> Entry {
        guard let entry = try all.first(where: { $0.id == id }) else { throw Failure.missing }
        return entry
    }

    @discardableResult func add(_ id: String, cookies: String, key: String? = nil) throws -> Entry {
        guard Self.validID(id), !cookies.isEmpty, key.map(Self.validKey) ?? true else { throw Failure.invalid }
        var book = try read()
        if let at = book.entries.firstIndex(where: { $0.id == id }) {
            book.entries[at].cookies = cookies
            // Signing in again must retain the key of the protected data already on this device.
            if book.entries[at].chatKey == nil { book.entries[at].chatKey = key }
        } else { book.entries.append(Entry(id: id, name: "", cookies: cookies, chatKey: key)) }
        try write(book)
        return book.entries.first { $0.id == id }!
    }

    func select(_ id: String?) throws {
        var book = try read()
        guard id == nil || book.entries.contains(where: { $0.id == id }) else { throw Failure.missing }
        guard book.selected != id else { return }
        book.selected = id
        try write(book)
    }

    static func cleanName(_ name: String) -> String {
        String(name.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(160))
    }

    func name(_ id: String, _ name: String) throws {
        var book = try read()
        let clean = Self.cleanName(name)
        guard !clean.isEmpty, let at = book.entries.firstIndex(where: { $0.id == id }), book.entries[at].name != clean else { return }
        book.entries[at].name = clean
        try write(book)
    }

    func key(_ id: String, make: () throws -> String) throws -> String {
        var book = try read()
        guard let at = book.entries.firstIndex(where: { $0.id == id }) else { throw Failure.missing }
        if let key = book.entries[at].chatKey { return key }
        let key = try make()
        guard Self.validKey(key) else { throw Failure.invalid }
        book.entries[at].chatKey = key
        try write(book)
        return key
    }

    func remove(_ id: String) throws {
        var book = try read()
        guard book.entries.contains(where: { $0.id == id }) else { throw Failure.missing }
        book.entries.removeAll { $0.id == id }
        if book.selected == id { book.selected = nil }
        try write(book)
    }

    /// Called only after Rust has identified the legacy cookies. Old items remain until this save succeeds.
    func migrate(_ id: String, cookies: String, key: String?) throws {
        var book = try read()
        guard Self.validID(id), !cookies.isEmpty, key.map(Self.validKey) ?? true else { throw Failure.invalid }
        if !book.entries.contains(where: { $0.id == id }) {
            book.entries.append(Entry(id: id, name: "", cookies: cookies, chatKey: key))
            if book.selected == nil { book.selected = id }
            try write(book)
        }
    }

    private func read() throws -> Book {
        guard let data = try storage.read() else { return Book() }
        guard let book = try? JSONDecoder().decode(Book.self, from: data), book.version == 1,
              Set(book.entries.map(\.id)).count == book.entries.count,
              book.entries.allSatisfy({ Self.validID($0.id) && !$0.cookies.isEmpty && ($0.chatKey.map(Self.validKey) ?? true) }),
              book.selected == nil || book.entries.contains(where: { $0.id == book.selected }) else { throw Failure.unreadable }
        return book
    }

    private func write(_ book: Book) throws { try storage.write(JSONEncoder().encode(book)) }

    static func validID(_ id: String) -> Bool {
        !id.isEmpty && id.count <= 32 && id.utf8.allSatisfy { $0 >= 48 && $0 <= 57 } && id.contains { $0 != "0" }
    }

    static func validKey(_ key: String) -> Bool {
        key.utf8.count == 64 && key.utf8.allSatisfy { (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) }
    }
}
