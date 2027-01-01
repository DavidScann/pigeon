import Foundation

@main struct AccountPrivacyChecks {
    private static var checks = 0
    private final class Fixture {
        let domain = "pigeon-account-privacy-" + UUID().uuidString
        let defaults: UserDefaults
        init() { defaults = UserDefaults(suiteName: domain)!; defaults.removePersistentDomain(forName: domain) }
        deinit { defaults.removePersistentDomain(forName: domain) }
        func migrate(_ account: String?) { AccountPrivacy.migrate(activeAccount: account, defaults: defaults, domainName: domain) }
        func sharing(_ account: String? = "111") -> Bool { AccountPrivacy.sharesActivity(account, defaults: defaults) }
        func previews(_ account: String? = "111") -> Bool { AccountPrivacy.previews(account, defaults: defaults) }
        func activity(_ enabled: Bool, _ account: String = "111") { AccountPrivacy.setActivity(enabled, account: account, defaults: defaults) }
        func previews(_ enabled: Bool, _ account: String = "111") { AccountPrivacy.setPreviews(enabled, account: account, defaults: defaults) }
    }

    static func check(_ value: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1; precondition(value(), "AccountPrivacyChecks:\(line): \(why)")
    }

    static func main() {
        do {
            let f = Fixture()
            check(!f.sharing(), "new account shares no activity")
            check(f.previews(), "new unlocked install follows Android preview default")
            f.defaults.set(true, forKey: "lock")
            check(!f.previews(), "app lock defaults an unconfigured account to hidden previews")
            f.previews(true)
            check(f.previews() && !f.previews("222"), "explicit account opt-in is independent of locked defaults")
            f.defaults.set(false, forKey: "lock")
            f.previews(false)
            check(!f.previews(), "explicit preview refusal survives removing app lock")
        }
        do {
            let f = Fixture()
            f.defaults.register(defaults: ["share_activity": true, "previews": true])
            f.migrate("111")
            check(!f.sharing() && !f.sharing("222"), "registered legacy UI defaults never become an activity opt-in")
            check(f.defaults.dictionary(forKey: AccountPrivacy.storageKey)?["migrated"] as? Bool == true, "empty migration is remembered")
        }
        do {
            let f = Fixture()
            f.defaults.set(true, forKey: "share_activity"); f.defaults.set(false, forKey: "previews")
            f.migrate("111")
            check(f.sharing() && !f.previews(), "explicit choices are adopted by already-active account")
            check(!f.sharing("222") && !f.previews("222"), "switching cannot inherit old activity opt-in or reveal previously hidden previews")
            f.migrate("222")
            check(!f.sharing("222"), "migration does not run again on switch")
            f.previews(true, "222"); f.activity(true, "222")
            check(f.sharing("222") && f.previews("222") && !f.previews(), "another account can explicitly opt in independently")
            f.activity(false)
            check(!f.sharing() && f.sharing("222"), "turning one account off leaves another account on")
            check(f.defaults.bool(forKey: "share_activity"), "legacy global is not used as a live binding")
        }
        do {
            let f = Fixture()
            f.defaults.set(true, forKey: "share_activity"); f.defaults.set(true, forKey: "previews"); f.defaults.set(true, forKey: "lock")
            f.migrate("111")
            check(f.sharing() && f.previews(), "explicit legacy opt-ins survive app lock for already-active account")
            check(!f.sharing("222") && !f.previews("222"), "explicit legacy opt-ins do not apply to another account")
            AccountPrivacy.remove("111", defaults: f.defaults)
            f.migrate("111")
            check(!f.sharing() && !f.previews(), "remove/re-add neither preserves activity opt-in nor re-adopts old globals")
            check(f.defaults.dictionary(forKey: AccountPrivacy.storageKey)?["migrated"] as? Bool == true, "removal preserves migration marker")
        }
        do {
            let f = Fixture()
            f.activity(false); f.previews(false)
            f.defaults.set(true, forKey: "share_activity"); f.defaults.set(true, forKey: "previews")
            f.migrate("111")
            check(!f.sharing() && !f.previews(), "new account-specific choices always win over legacy values")
        }
        do {
            let f = Fixture()
            f.defaults.set(true, forKey: "share_activity"); f.defaults.set(false, forKey: "previews")
            f.migrate(nil); f.migrate("222")
            check(!f.sharing("222") && !f.previews("222"), "no saved active account consumes migration without granting opt-ins later")
        }
        for malformed: Any in ["true", NSNumber(value: 1), ["enabled": true]] {
            let f = Fixture()
            f.defaults.set(malformed, forKey: "share_activity"); f.defaults.set(malformed, forKey: "previews")
            f.migrate("111")
            check(!f.sharing() && !f.previews() && !f.previews("222"), "malformed legacy values fail closed")
            f.defaults.set(["accounts": ["111": ["activity": malformed, "previews": malformed]]], forKey: AccountPrivacy.storageKey)
            check(!f.sharing() && !f.previews(), "malformed scoped choices never become consent")
        }
        for broken: Any in ["corrupt", ["accounts": "corrupt"], ["accounts": ["111": "corrupt"]], ["preview_default": "false"]] {
            let f = Fixture()
            f.defaults.set(broken, forKey: AccountPrivacy.storageKey)
            check(!f.sharing() && !f.previews(), "damaged root, accounts, record and fallback all hide previews")
            f.activity(true, "222")
            check(!f.previews(), "repairing another account activity cannot reveal previews from damaged preferences")
            AccountPrivacy.remove("222", defaults: f.defaults)
            check(!f.previews(), "removing another account cannot turn damaged preferences into a preview opt-in")
        }
        do {
            let f = Fixture()
            f.activity(true); f.previews(false); f.activity(true, "222"); f.previews(true, "222")
            AccountPrivacy.remove("111", defaults: f.defaults)
            check(!f.sharing() && f.sharing("222") && f.previews("222"), "removal cleans only its account")
            for invalid: String? in [nil, "", "../111", " 111", "111 ", "１", String(repeating: "1", count: 33)] {
                AccountPrivacy.setActivity(true, account: invalid, defaults: f.defaults)
                AccountPrivacy.setPreviews(true, account: invalid, defaults: f.defaults)
                check(!f.sharing(invalid) && !f.previews(invalid), "unknown or malformed account cannot grant activity or previews")
            }
        }
        print("AccountPrivacyChecks: \(checks) checks passed")
    }
}
