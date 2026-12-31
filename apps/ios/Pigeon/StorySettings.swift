import SwiftUI

@MainActor struct StorySettings: View {
    @EnvironmentObject private var model: Model
    @AppStorage("stories") private var stories = false
    @AppStorage(Choice.receipts) private var receipts = true

    var body: some View {
        Toggle(isOn: $stories) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Notes and stories")
                Text("Show notes and stories above your chats. Off by default.").font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityIdentifier("story.enabled")
        if stories {
            Toggle(isOn: $receipts) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Story read receipts")
                    Text("Let people know when you view their stories. Uses the same switch as Typing and read receipts.").font(.caption).foregroundStyle(.secondary)
                }
            }
            .accessibilityIdentifier("story.receipts")
            .onChange(of: receipts) { on in Task { _ = try? await model.ask("activity", ["share": on]) } }
            Text("Sharing a photo adds it to your story on Facebook and Messenger for 24 hours. You’ll see its audience before you share.").font(.caption).foregroundStyle(.secondary)
        }
    }
}
