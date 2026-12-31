import SwiftUI

/// Resolve the saved original before using its preview. Expired and view-once media stay text-only.
struct QuoteThumbnail: View {
    @EnvironmentObject private var model: Model
    let thread, id: String
    @State private var image: UIImage?
    private struct Key: Hashable { let thread, id: String; let generation, revision: Int; let hidden: Bool }

    var body: some View {
        let key = Key(thread: thread, id: id, generation: model.accountGeneration, revision: model.revision, hidden: model.hidden)
        ZStack {
            if !model.hidden, let image {
                Image(uiImage: image).resizable().scaledToFill().frame(width: 38, height: 38)
                    .clipShape(RoundedRectangle(cornerRadius: 6)).accessibilityHidden(true)
            }
        }
        .task(id: key) {
            image = nil
            guard !key.hidden, let account = model.account, !id.isEmpty,
                  let row = (try? await model.ask("from", ["message": id, "limit": 1], in: thread))?.rows("rows").first,
                  model.isCurrentAccount(key.generation), !Task.isCancelled, !model.hidden else { return }
            let original = Message(row, me: account)
            guard original.id == id, original.thread == thread, !original.event, !original.unsent,
                  original.kind.pictured || original.kind == .sticker else { return }
            let media = model.media
            let preview = model.sparing ? media.cached(original) : await media.still(original)
            guard !Task.isCancelled, model.isCurrentAccount(key.generation), !model.hidden else { return }
            image = preview
        }
    }
}
