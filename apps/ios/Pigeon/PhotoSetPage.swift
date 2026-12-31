import SwiftUI

/// Every picture in selection order, including the ones behind the front of a pile.
struct PhotoSetPage: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var chat: Conversation
    let photos: [Message]
    @State private var viewed: Message?

    var body: some View {
        NavigationStack {
            GeometryReader { space in
                let edge = min(260, max(1, (space.size.width - 48) / 2))
                ScrollView {
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 16), GridItem(.flexible())], alignment: .center, spacing: 16) {
                        ForEach(Array(photos.enumerated()), id: \.element.id) { index, photo in
                            Button { viewed = photo } label: {
                                Tile(message: photo, galleryEdge: edge).frame(maxWidth: .infinity)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(PhotoRuns.position(photo, at: index, count: photos.count))
                            .accessibilityIdentifier("photo-set-item-" + photo.id)
                        }
                    }
                    .padding(16)
                }
            }
            .navigationTitle(PhotoRuns.title(photos)).navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
        // A pile is its own album. Closing the viewer returns to all of its photos.
        .fullScreenCover(item: $viewed) {
            Viewer(start: $0, chat: chat, among: Array(photos.reversed()), reply: { _ in })
        }
    }
}
