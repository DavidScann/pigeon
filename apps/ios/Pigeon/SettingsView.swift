import SwiftUI

struct SettingsView: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @State private var asking = false
    @State private var leaving = false
    @State private var busy = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Encrypted chats", value: encryption)
                    if model.encryption == "not_registered" { Button("Turn on encrypted chats") { asking = true } }
                } footer: {
                    Text("Most one-to-one chats are end-to-end encrypted. Messages that arrive after you turn this on show up here. Older ones don’t yet.")
                }
                Section { } footer: {
                    Text("iPhone closes Pigeon’s connection when you leave the app, so new messages arrive when you open it. There are no notifications yet.")
                }
                Section { Button("Log out", role: .destructive) { leaving = true }.disabled(busy) } footer: {
                    Text("Pigeon \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "") (\(Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "")). Unofficial. Not made by Meta.")
                }
            }
            .navigationTitle("Settings").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .overlay { if busy { ProgressView() } }
            .alert("Turn on encrypted chats?", isPresented: $asking) {
                Button("Cancel", role: .cancel) {}
                Button("Turn on") { Task { _ = await model.turnOnEncryption() } }
            } message: { Text("This adds Pigeon as a new device on your Messenger account. People you chat with may see that you have a new device.") }
            .alert("Log out?", isPresented: $leaving) {
                Button("Cancel", role: .cancel) {}
                Button("Log out", role: .destructive) { busy = true; Task { await model.signOut(); dismiss() } }
            } message: { Text("This removes your chats and login from this device.") }
        }
    }

    private var encryption: String {
        switch model.encryption {
        case "online": return "On"
        case "registering": return "Turning on…"
        case "connecting": return "Connecting…"
        case "failed": return "Couldn’t connect"
        default: return "Off"
        }
    }
}
