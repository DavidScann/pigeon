import SwiftUI

/// The same native chooser is available from Menu and after the current account is removed.
struct AccountView: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @State private var removing: AccountSummary?
    @State private var login: AccountLogin?

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(model.savedAccounts) { entry in
                        HStack(spacing: 10) {
                            Image(systemName: entry.id == model.account ? "checkmark.circle.fill" : "person.crop.circle")
                                .foregroundStyle(entry.id == model.account ? Color.pigeon : .secondary)
                                .font(.title2).accessibilityHidden(true)
                            Button {
                                Task { if await model.switchAccount(entry.id) { dismiss() } }
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.title).foregroundStyle(.primary)
                                    Text(entry.id == model.account ? (model.expired ? "Log in again to connect" : "Current account") : "Saved on this device")
                                        .font(.caption).foregroundStyle(.secondary)
                                }.frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(entry.id == model.account)
                            Menu {
                                Button { login = AccountLogin(expected: entry.id) } label: { Label("Log in again", systemImage: "arrow.clockwise") }
                                Button(role: .destructive) { removing = entry } label: { Label("Remove from this device", systemImage: "trash") }
                            } label: { Image(systemName: "ellipsis.circle").frame(minWidth: 44, minHeight: 44).contentShape(Rectangle()) }
                            .accessibilityLabel("Options for \(entry.title)")
                        }
                        .pigeonPhotoRow()
                    }
                    Button { login = AccountLogin(expected: nil) } label: { Label("Add account", systemImage: "person.badge.plus") }
                } footer: {
                    Text("Only the current account connects. Chats, drafts, unsent messages and encryption keys stay with each account. Pending sends must finish before switching.")
                }
            }
            .pigeonGroups()
            .navigationTitle("Accounts").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .disabled(model.accountBusy || model.hidden)
            .overlay { if model.accountBusy { ProgressView("Changing account…").padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12)) } }
            .confirmationDialog("Remove \(removing?.title ?? "account")?", isPresented: Binding { removing != nil } set: { if !$0 { removing = nil } }, titleVisibility: .visible) {
                if let removing {
                    Button("Remove from this device", role: .destructive) {
                        Task { _ = await model.removeAccount(removing.id); self.removing = nil }
                    }
                }
                Button("Cancel", role: .cancel) { removing = nil }
            } message: {
                Text("This removes this account’s login, chats, drafts, unsent messages and encryption keys from this device. Other saved accounts stay here.")
            }
            .sheet(item: $login) { LoginSheet(expectedAccount: $0.expected) }
        }
        .interactiveDismissDisabled(model.accountBusy)
    }
}

private struct AccountLogin: Identifiable {
    let expected: String?
    var id: String { expected ?? "add" }
}

/// Used on a cold launch when saved accounts exist but none is selected. The ordinary Lock window
/// continues to protect all other lifecycle changes, including sheets and the app switcher.
struct AccountUnlockView: View {
    let unlock: () async -> Void
    @State private var busy = false

    var body: some View {
        ZStack {
            Color(.systemBackground).ignoresSafeArea()
            PigeonPrompt {
                ZStack { Image("Bird").resizable(); Image("Wing").resizable() }.frame(width: 76, height: 76).accessibilityHidden(true)
                Text("Pigeon is locked.")
                Button("Unlock") { Task { busy = true; await unlock(); busy = false } }
                    .buttonStyle(.borderedProminent).controlSize(.large).buttonBorderShape(.capsule).tint(Color.pigeon).disabled(busy)
            }
        }
    }
}
