import SwiftUI

/// Dismiss the presented sheet directly, even when its originating list row refreshes.
struct ChatPreviewSheet: View {
    @Environment(\.dismiss) private var dismiss
    let spot: Spot
    let account: String?
    let inbox: String

    var body: some View {
        NavigationStack {
            ChatPreviewView(spot: spot, account: account, inbox: inbox, compact: false)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { dismiss() }.accessibilityIdentifier("chat-preview-done")
                    }
                }
        }
    }
}

/// The native context menu's preview, with no composer, media, profile loads or message actions.
struct ChatPreviewView: View {
    @EnvironmentObject private var model: Model
    @Environment(\.scenePhase) private var scene
    /// Keep the presentation's owner even if SwiftUI rebuilds its row for another account.
    @State private var origin: Origin
    @State private var state = ChatPreview.State()

    private struct Origin {
        let spot: Spot
        let account: String?
        let inbox: String
    }

    private let compact: Bool

    init(spot: Spot, account: String?, inbox: String, compact: Bool = true) {
        self.compact = compact
        _origin = State(initialValue: Origin(spot: spot, account: account, inbox: inbox))
    }

    private struct Reading: Equatable {
        let scope: ChatPreview.Scope?
        let revision: Int
        let allowed: Bool
    }

    private var allowed: Bool { !model.hidden && scene == .active }
    private var scope: ChatPreview.Scope? {
        guard origin.account == model.account, origin.inbox == model.inbox else { return nil }
        return ChatPreview.Scope(account: origin.account, inbox: origin.inbox, thread: origin.spot.id, group: origin.spot.group)
    }
    private var reading: Reading { Reading(scope: scope, revision: model.revision, allowed: allowed) }

    var body: some View {
        VStack(spacing: 0) {
            VStack(spacing: 2) {
                Text(verbatim: allowed && scope != nil ? origin.spot.name : "Chat preview")
                    .font(.headline).lineLimit(compact ? 1 : nil).accessibilityIdentifier("chat-preview-title")
                Text("Recent saved messages").font(.caption).foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.horizontal, 16).padding(.vertical, 8)
            Divider()
            content
        }
        .frame(width: compact ? 300 : nil, height: compact ? 400 : nil)
        .background(Color(.systemBackground))
        .privacySensitive()
        .accessibilityElement(children: .contain)
        .task(id: reading) { await read() }
        .onDisappear { state.clear() }
    }

    @ViewBuilder private var content: some View {
        switch state.shown(in: scope, allowed: allowed) {
        case .loading:
            ProgressView("Loading saved messages…").frame(maxWidth: .infinity, maxHeight: .infinity)
        case .empty:
            placeholder("No messages yet", icon: "bubble.left.and.bubble.right")
        case .unavailable:
            placeholder("Saved messages are unavailable", icon: "exclamationmark.bubble")
        case .hidden:
            placeholder("Preview hidden", icon: "lock")
        case .messages(let rows):
            ScrollViewReader { reader in
                ScrollView {
                    LazyVStack(spacing: 6) {
                        ForEach(rows) { ChatPreviewBubble(entry: $0) }
                        Color.clear.frame(height: 1).id("latest")
                    }
                    .padding(.horizontal, 12).padding(.vertical, 8)
                }
                .onAppear { reader.scrollTo("latest", anchor: .bottom) }
            }
        }
    }

    private func placeholder(_ text: String, icon: String) -> some View {
        VStack(spacing: 10) {
            Image(systemName: icon).font(.title2).accessibilityHidden(true)
            Text(verbatim: text).multilineTextAlignment(.center)
        }
        .foregroundStyle(.secondary).padding(20).frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @MainActor private func read() async {
        guard let ticket = state.begin(scope, allowed: allowed) else { return }
        let entries = try? await ChatPreview.read(ticket) { try await Engine.ask($0) }
        guard !Task.isCancelled else { return }
        state.finish(ticket, entries: entries, current: scope, allowed: allowed)
    }
}

private struct ChatPreviewBubble: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let entry: ChatPreview.Entry

    var body: some View {
        if entry.event {
            Text(verbatim: entry.text).font(.caption).foregroundStyle(.secondary)
                .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 4)
                .accessibilityIdentifier("chat-preview-message-" + entry.id)
        } else {
            HStack {
                if entry.own { Spacer(minLength: 24) }
                VStack(alignment: .leading, spacing: 4) {
                    if let author = entry.author {
                        Text(verbatim: author).font(.caption.weight(.semibold)).lineLimit(typeSize.isAccessibilitySize ? nil : 1)
                            .accessibilityIdentifier("chat-preview-author-" + entry.id)
                    }
                    Text(verbatim: entry.text).font(.subheadline).lineLimit(typeSize.isAccessibilitySize ? nil : 6)
                        .accessibilityIdentifier("chat-preview-message-" + entry.id)
                    if let date = entry.at {
                        Text(date, style: .time).font(.caption2).opacity(0.7)
                    }
                }
                .padding(.horizontal, 11).padding(.vertical, 8)
                .foregroundStyle(entry.own ? Color.white : Color.primary)
                .background(entry.own ? Color.pigeon : Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 15))
                if !entry.own { Spacer(minLength: 24) }
            }
        }
    }
}
