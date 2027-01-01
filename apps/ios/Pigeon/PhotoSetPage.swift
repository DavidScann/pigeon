import SwiftUI

/// Every picture in selection order, including the ones behind the front of a pile.
struct PhotoSetPage: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @EnvironmentObject private var chat: Conversation
    let photos: [Message]
    @State private var viewed: Message?

    var body: some View {
        NavigationStack {
            GeometryReader { space in
                // Larger cells keep load labels readable at accessibility text sizes.
                let minimum: CGFloat = dynamicTypeSize.isAccessibilitySize ? 220 : 140
                let count = max(1, Int((space.size.width - 16) / (minimum + 8)))
                let edge = min(260, max(1, (space.size.width - 24 - CGFloat(count - 1) * 8) / CGFloat(count)))
                ScrollView {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: count), alignment: .center, spacing: 8) {
                        ForEach(Array(photos.enumerated()), id: \.element.id) { index, photo in
                            Button { viewed = photo } label: {
                                Tile(message: photo, galleryEdge: edge).frame(maxWidth: .infinity, minHeight: 44).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(PhotoRuns.position(photo, at: index, count: photos.count))
                            .accessibilityIdentifier("photo-set-item-" + photo.id)
                        }
                    }
                    .padding(12)
                }
            }
            .navigationTitle(PhotoRuns.title(photos)).navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
        // A pile is its own album. Closing the viewer returns to all of its photos.
        .fullScreenCover(item: $viewed) {
            Viewer(start: $0, chat: chat, among: Array(photos.reversed()))
        }
    }
}
