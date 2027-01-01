import SwiftUI

/// The details button, inbox swipe and inbox menu all ask for the same explicit scope.
struct ChatMutePicker: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var keep: Keep
    @Environment(\.dismiss) private var dismiss
    let spot: Spot
    @State private var info: Info?
    @State private var read = false
    @State private var working = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    controls(.device, muted: keep.muted(spot.id))
                } header: { Text(ChatMuteScope.device.title) } footer: {
                    Text("This changes notifications from this Pigeon installation. Your account mute stays as it is.")
                }
                Section {
                    if let info, info.mute {
                        controls(.account, muted: info.muted)
                            .disabled(!model.online || !model.sendingAllowed)
                    } else if read {
                        Text(info == nil ? "Account mute settings couldn’t be read." : "Account mute isn’t available for this chat.")
                            .foregroundStyle(.secondary)
                    } else { ProgressView("Reading account mute…") }
                } header: { Text(ChatMuteScope.account.title) } footer: {
                    Text(!model.online ? "Connect to change mute on your account." : !model.sendingAllowed
                         ? "Turn on Allow sending in Settings to change mute on your account."
                         : "This changes Messenger notifications on all your devices. This device’s separate mute stays as it is.")
                }
            }
            .pigeonGroups()
            .disabled(working || model.account == nil || model.accountBusy)
            .navigationTitle("Chat notifications").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .task(id: model.revision) {
                let generation = model.accountGeneration
                let found = await model.info(spot.id)
                guard model.isCurrentAccount(generation), !Task.isCancelled else { return }
                info = found
                read = true
            }
            .onChange(of: model.accountGeneration) { _ in dismiss() }
        }
    }

    @ViewBuilder private func controls(_ scope: ChatMuteScope, muted: Bool) -> some View {
        Label(muted ? "Muted" : "Not muted", systemImage: muted ? "bell.slash" : "bell")
            .foregroundStyle(.secondary)
        if muted {
            Button(scope.action(muted: true)) { mute(scope, minutes: 0) }
                .accessibilityIdentifier("chat.mute.\(scope.rawValue).unmute")
        }
        Menu(muted ? "Change mute duration" : scope.action(muted: false)) {
            ForEach([(15, "For 15 minutes"), (60, "For 1 hour"), (480, "For 8 hours"), (1440, "For 24 hours")], id: \.0) { minutes, name in
                Button(name) { mute(scope, minutes: minutes) }
            }
            Button("Until I turn it back on") { mute(scope, minutes: nil) }
        }
        .accessibilityIdentifier("chat.mute.\(scope.rawValue).duration")
    }

    private func mute(_ scope: ChatMuteScope, minutes: Int?) {
        working = true
        Task {
            await model.mute(spot.id, minutes: minutes, scope: scope)
            working = false
            dismiss()
        }
    }
}
