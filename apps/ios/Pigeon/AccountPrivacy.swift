import Foundation
import CoreFoundation

/// Device privacy choices belong to an account, including while another account is open.
enum AccountPrivacy {
    static let storageKey = "account_privacy.v1"

    /// Call once after reading the saved selection successfully, before opening any session.
    /// Registered UI defaults are not evidence that someone chose to share their activity.
    static func migrate(activeAccount: String?, defaults: UserDefaults = .standard,
                        domainName: String? = Bundle.main.bundleIdentifier) {
        var saved = state(defaults)
        guard boolean(saved["migrated"]) != true else { return }
        let legacy = domainName.flatMap { defaults.persistentDomain(forName: $0) } ?? [:]
        if let account = valid(activeAccount) {
            var accounts = saved["accounts"] as? [String: Any] ?? [:]
            var choices = accounts[account] as? [String: Any] ?? [:]
            for (old, new) in [("share_activity", "activity"), ("previews", "previews")] {
                if choices[new] == nil, let value = legacy[old] { choices[new] = boolean(value) ?? false }
            }
            accounts[account] = choices
            saved["accounts"] = accounts
        }
        // A previous explicit refusal must not turn into revealed content when switching to
        // an unconfigured account. An old opt-in never establishes a global opt-in.
        if let previous = legacy["previews"], boolean(previous) != true { saved["preview_default"] = false }
        saved["migrated"] = true
        // The marker and adopted choices are one preference write, so an interrupted migration
        // cannot attach the legacy opt-in to a different account on a later launch.
        defaults.set(saved, forKey: storageKey)
    }

    /// Android starts every account with typing and read receipts off until explicitly enabled.
    static func sharesActivity(_ account: String?, defaults: UserDefaults = .standard) -> Bool {
        guard let account = valid(account) else { return false }
        return boolean(choices(account, defaults)["activity"]) ?? false
    }

    /// An unconfigured account follows Android: app lock hides previews by default.
    /// A migrated refusal is also retained as a conservative floor until this account opts in.
    static func previews(_ account: String?, defaults: UserDefaults = .standard) -> Bool {
        guard let account = valid(account) else { return false }
        let saved = state(defaults)
        if let raw = saved["accounts"] {
            guard let accounts = raw as? [String: Any] else { return false }
            if let raw = accounts[account], !(raw is [String: Any]) { return false }
        }
        if let chosen = choices(account, defaults)["previews"] { return boolean(chosen) ?? false }
        if defaults.object(forKey: storageKey) != nil && defaults.dictionary(forKey: storageKey) == nil { return false }
        if let floor = saved["preview_default"], boolean(floor) == nil { return false }
        return (boolean(saved["preview_default"]) ?? true) && !defaults.bool(forKey: "lock")
    }

    static func setActivity(_ enabled: Bool, account: String?, defaults: UserDefaults = .standard) {
        set(enabled, key: "activity", account: account, defaults: defaults)
    }

    static func setPreviews(_ enabled: Bool, account: String?, defaults: UserDefaults = .standard) {
        set(enabled, key: "previews", account: account, defaults: defaults)
    }

    static func remove(_ account: String, defaults: UserDefaults = .standard) {
        guard let account = valid(account) else { return }
        var saved = state(defaults), accounts = state(defaults)["accounts"] as? [String: Any] ?? [:]
        accounts.removeValue(forKey: account)
        saved["accounts"] = accounts
        // Keep the migration marker: removing and adding someone must not re-adopt old globals.
        defaults.set(saved, forKey: storageKey)
    }

    private static func valid(_ account: String?) -> String? {
        guard let account, !account.isEmpty, account.utf8.count <= 32,
              account.utf8.allSatisfy({ (48...57).contains($0) }) else { return nil }
        return account
    }

    private static func state(_ defaults: UserDefaults) -> [String: Any] {
        guard let raw = defaults.object(forKey: storageKey) else { return [:] }
        guard var saved = raw as? [String: Any] else { return ["migrated": true, "preview_default": false] }
        // Repairing one account must not turn a damaged preference store into a preview opt-in
        // for every other account. Keep that refusal through subsequent writes and removals.
        if let accounts = saved["accounts"], !(accounts is [String: Any]) { saved["preview_default"] = false }
        return saved
    }
    private static func choices(_ account: String, _ defaults: UserDefaults) -> [String: Any] {
        (state(defaults)["accounts"] as? [String: Any])?[account] as? [String: Any] ?? [:]
    }

    private static func boolean(_ value: Any?) -> Bool? {
        guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
        return number.boolValue
    }

    private static func set(_ enabled: Bool, key: String, account: String?, defaults: UserDefaults) {
        guard let account = valid(account) else { return }
        var saved = state(defaults), accounts = state(defaults)["accounts"] as? [String: Any] ?? [:]
        var choices = accounts[account] as? [String: Any] ?? [:]
        if let raw = accounts[account], !(raw is [String: Any]) { choices["previews"] = false }
        choices[key] = enabled
        accounts[account] = choices
        saved["accounts"] = accounts
        defaults.set(saved, forKey: storageKey)
    }
}
