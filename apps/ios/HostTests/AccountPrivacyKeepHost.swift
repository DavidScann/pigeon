import Foundation

// Linux has no SwiftUI; the production Keep implementation is compiled with only these
// observation declarations replaced. Its Codable model and file persistence are unchanged.
protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> {
    var wrappedValue: Value
    init(wrappedValue: Value) { self.wrappedValue = wrappedValue }
}

@main struct AccountPrivacyKeepChecks {
    @MainActor private static var checks = 0
    @MainActor static func check(_ value: @autoclosure () -> Bool, _ why: String, line: UInt = #line) {
        checks += 1; precondition(value(), "AccountPrivacyKeepChecks:\(line): \(why)")
    }

    @MainActor static func main() throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let first = root.appendingPathComponent("111"), second = root.appendingPathComponent("222")
        try FileManager.default.createDirectory(at: first, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: second, withIntermediateDirectories: true)
        try Data(#"{"muted":{"chat":-1},"drafts":{"other":{"text":"keep this draft","mentions":[]}}}"#.utf8)
            .write(to: first.appendingPathComponent("keep.json"))
        let keep = Keep()
        keep.open(first)
        check(keep.muted("chat") && !keep.mentionsWhenMuted("chat"), "old muted chats migrate with the mention exception off")
        keep.mentionsWhenMuted("chat", true)
        check(keep.serverTheme(778, in: "chat") == 778, "a positive server theme is remembered")
        keep.dress("chat", theme: 777)
        keep.change { $0.offeredRestore = true }
        keep.write()
        check(keep.mentionsWhenMuted("chat") && !keep.mentionsWhenMuted("other"), "exception belongs only to its chat")
        keep.close(); keep.open(first)
        check(keep.mentionsWhenMuted("chat"), "immediate account close preserves the chosen exception")
        check(keep.saved.offeredRestore == true && keep.saved.themes?["chat"] == 777, "restore and device choices survive cold launch")
        check(keep.serverTheme(0, in: "chat") == 778 && keep.serverTheme(nil, in: "chat") == 778, "offline and early sync retain the shared choice")
        check(keep.muted("chat") && keep.draft("other")?.text == "keep this draft", "saving the exception retains mute and draft")
        keep.close(); keep.open(second)
        check(!keep.mentionsWhenMuted("chat"), "identical chat ID on another account is off")
        check(keep.saved.offeredRestore == nil && keep.serverTheme(0, in: "chat") == nil, "another account gets its own restore prompt and theme")
        keep.close(); keep.open(first)
        check(keep.serverTheme(-1, in: "chat") == nil && keep.saved.themes?["chat"] == 777, "clearing shared appearance retains a device override")
        keep.mentionsWhenMuted("chat", false)
        keep.close(); keep.open(first)
        check(!keep.mentionsWhenMuted("chat") && keep.saved.mentionsWhenMuted?["chat"] == nil, "revocation removes the entry and survives reopening")
        keep.mentionsWhenMuted("", true)
        check(keep.saved.mentionsWhenMuted?[""] == nil, "invalid chat cannot acquire an exception")
        keep.close()
        print("AccountPrivacyKeepChecks: \(checks) checks passed")
    }
}
