import SwiftUI

@MainActor struct StorySettings: View {
    @EnvironmentObject private var model: Model
    @AppStorage("stories") private var stories = false

    var body: some View {
        Toggle(isOn: $stories) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Notes and stories")
                Text("See friends’ notes and daily moments above Chats, or share your own. Off by default.").font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityIdentifier("story.enabled")
        if stories {
            Toggle(isOn: Binding { model.activitySharing } set: { model.setActivitySharing($0) }) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Story read receipts")
                    Text("Let people know when you view their stories. Uses the same switch as Typing and read receipts.").font(.caption).foregroundStyle(.secondary)
                }
            }
            .accessibilityIdentifier("story.receipts")
            .disabled(model.account == nil || model.accountBusy)
            Text("Tap a note bubble to read or reply. Tap a story ring to watch. You choose who can see each note before sharing.")
                .font(.caption).foregroundStyle(.secondary).accessibilityIdentifier("story.help")
            Text("Sharing a photo adds it to your story on Facebook and Messenger for 24 hours. You’ll see its audience before you share.").font(.caption).foregroundStyle(.secondary)
        }
    }
}
