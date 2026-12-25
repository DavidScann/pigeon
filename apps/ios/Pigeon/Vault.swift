import Foundation
import Security

/// What must stay secret: the Facebook session and the key of the encrypted chats. Both live in the
/// keychain of this device only, and are never part of a backup.
enum Vault {
    enum Item: String { case session, chatKey }

    static func read(_ item: Item) -> String? {
        var query = base(item)
        query[kSecReturnData as String] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    @discardableResult static func save(_ item: Item, _ text: String) -> Bool {
        remove(item)
        var query = base(item)
        query[kSecValueData as String] = Data(text.utf8)
        query[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(query as CFDictionary, nil) == errSecSuccess
    }

    static func remove(_ item: Item) { SecItemDelete(base(item) as CFDictionary) }

    /// 32 random bytes as hexadecimal, made once. Nil when the keychain does not keep them.
    static func chatKey() -> String? {
        if let key = read(.chatKey) { return key }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else { return nil }
        let key = bytes.map { String(format: "%02x", $0) }.joined()
        return save(.chatKey, key) ? key : nil
    }

    private static func base(_ item: Item) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "pigeon", kSecAttrAccount as String: item.rawValue]
    }
}
