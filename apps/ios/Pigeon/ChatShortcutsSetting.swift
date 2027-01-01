import SwiftUI

struct ChatShortcutsSetting: View {
    @EnvironmentObject private var model: Model
    @AppStorage private var enabled: Bool
    @AppStorage(Choice.lock) private var lock = false

    init(account: String?) {
        _enabled = AppStorage(wrappedValue: false, ChatShortcutCatalog.preferenceKey(for: account ?? ""))
    }

    var body: some View {
        Toggle(isOn: Binding { enabled } set: { ChatShortcuts.setEnabled($0, for: model) }) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Recent chat shortcuts")
                Text(model.demo ? "Unavailable in the demo." : lock ? "Unavailable while App lock is on." : "Show recent chat names when you touch and hold Pigeon. Saved for this account.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityIdentifier("chatShortcuts.enabled")
        .disabled(model.account == nil || model.accountBusy || model.opening || model.hidden || model.demo
                  || model.expired || model.accountStorageUnavailable || (lock && !enabled))
        .onChange(of: lock) { _ in ChatShortcuts.privacyChanged() }
    }
}
