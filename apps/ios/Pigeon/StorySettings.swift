import SwiftUI

@MainActor struct StorySettings: View {
    @AppStorage("stories") private var stories = false

    var body: some View {
        Toggle("Notes and stories", isOn: $stories)
            .accessibilityHint("Show friends’ updates above your chats.")
            .accessibilityIdentifier("story.enabled")
    }
}
