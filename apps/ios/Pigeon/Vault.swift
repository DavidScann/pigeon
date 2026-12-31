import Foundation
import Security

/// Device-only Keychain storage. Account selection, logins and encryption keys change together in
/// one item. The original session/chatKey items are read only for the first migration.
@MainActor enum Vault {
    enum Item: String { case session, chatKey }
    enum Failure: Error, LocalizedError {
        case storage
        var errorDescription: String? { "This device couldn’t read or save your accounts in Keychain. Unlock the device and try again." }
    }

    static let accounts = AccountStore(storage: .init(
        read: { try data("accounts.v1") },
        write: { try saveData($0, as: "accounts.v1") }
    ))

    /// Compatibility for app lock and Compare keys: always the selected account, never a fallback
    /// to somebody else's legacy login after the account catalog has been created.
    static func read(_ item: Item) -> String? {
        do {
            if try data("accounts.v1") != nil {
                guard let entry = try accounts.selected else { return nil }
                return item == .session ? entry.cookies : entry.chatKey
            }
            return try legacy(item)
        } catch { return nil }
    }

    static func legacy(_ item: Item) throws -> String? {
        try data(item.rawValue).flatMap { String(data: $0, encoding: .utf8) }
    }

    static var needsMigration: Bool { get throws { try data("accounts.v1") == nil } }

    /// Only called after the complete replacement was saved successfully. A leftover legacy value
    /// is ignored once accounts.v1 exists, including after every account has been removed.
    static func clearLegacy() {
        for item in [Item.session, .chatKey] { SecItemDelete(base(item.rawValue) as CFDictionary) }
    }

    static func chatKey(for id: String) throws -> String { try accounts.key(id, make: makeKey) }

    private static func makeKey() throws -> String {
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else { throw Failure.storage }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    private static func data(_ name: String) throws -> Data? {
        var query = base(name)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &found)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = found as? Data else { throw Failure.storage }
        return data
    }

    private static func saveData(_ data: Data, as name: String) throws {
        let values: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        let status = SecItemUpdate(base(name) as CFDictionary, values as CFDictionary)
        if status == errSecSuccess { return }
        guard status == errSecItemNotFound else { throw Failure.storage }
        var query = base(name)
        values.forEach { query[$0.key] = $0.value }
        guard SecItemAdd(query as CFDictionary, nil) == errSecSuccess else { throw Failure.storage }
    }

    private static func base(_ name: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "pigeon", kSecAttrAccount as String: name]
    }
}
