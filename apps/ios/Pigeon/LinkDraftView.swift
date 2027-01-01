import SwiftUI

/// A draft card above the box. The first action explains and authorizes this site's anonymous visit.
struct LinkDraftView: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dynamicTypeSize) private var typeSize
    let candidate: LinkDraft.Candidate?
    /// Reads the live composer again after every suspension, including before the image request.
    let current: () -> LinkDraft.Candidate?
    @Binding var state: LinkDraft.State
    let accent: Color

    private var work: LinkDraft.Ticket? { state.work(for: candidate) }

    var body: some View {
        VStack(spacing: 0) {
            if let candidate, let presentation = state.presentation(for: candidate) {
                HStack(alignment: .top, spacing: 8) {
                    if case .card(let card) = presentation, let data = card.thumbnail?.jpeg, let image = UIImage(data: data) {
                        Image(uiImage: image).resizable().scaledToFill().frame(width: 44, height: 44)
                            .clipped().clipShape(RoundedRectangle(cornerRadius: 8)).accessibilityHidden(true)
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        switch presentation {
                        case .card(let card):
                            Text(verbatim: card.title).font(.footnote.bold()).lineLimit(typeSize.isAccessibilitySize ? 3 : 2)
                            if !card.description.isEmpty { Text(verbatim: card.description).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                            Text(verbatim: card.host).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                        case .loading:
                            HStack(spacing: 8) { ProgressView(); Text("Loading link preview…").font(.footnote) }
                            Text(verbatim: candidate.host).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        case .offer, .unavailable:
                            Button { state.authorize(current()) } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(presentation == .offer ? "Add link preview" : "Try link preview again").font(.footnote.weight(.semibold))
                                    Text(presentation == .offer ? "Visits this site to make a preview." : "Couldn’t load a preview. You can send the text.")
                                        .font(.caption).foregroundStyle(.secondary)
                                    Text(verbatim: candidate.host).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                                }
                                .multilineTextAlignment(.leading).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
                            }
                            .accessibilityIdentifier("link-draft-add")
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Button { state.dismiss(current()) } label: {
                        Image(systemName: "xmark").font(.footnote.bold()).frame(width: 44, height: 44).contentShape(Rectangle())
                    }
                    .accessibilityLabel("Remove preview").accessibilityIdentifier("link-draft-dismiss")
                }
                .padding(.leading, 16).padding(.trailing, 8).padding(.vertical, 4).tint(accent)
                .accessibilityIdentifier("link-draft")
            }
        }
        .onChange(of: candidate) { state.update($0) }
        .task(id: work) { await load() }
        .onDisappear { state.clear() }
    }

    @MainActor private func load() async {
        guard let ticket = work else { return }
        await LinkDraft.load(ticket, page: { link in
            try await model.ask("link_card", ["link": link], in: ticket.candidate.scope.thread, slow: true)
        }, picture: { url in
            guard !model.sparing, state.wants(ticket, current: current()) else { return nil }
            return try await LinkDraftPicture.load(url, model: model, thread: ticket.candidate.scope.thread)
        }, wanted: {
            state.wants(ticket, current: current())
        }, receive: { card in
            state.receive(card, for: ticket, current: current())
        })
        state.finish(ticket, current: current())
    }
}
