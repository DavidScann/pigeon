import SwiftUI

@MainActor struct StorySettings: View {
    @AppStorage("stories") private var stories = false

    var body: some View {
        Toggle(isOn: $stories) {
            Text("Notes and stories").fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityHint("Show friends’ updates above your chats.")
        .accessibilityIdentifier("story.enabled")
    }
}
