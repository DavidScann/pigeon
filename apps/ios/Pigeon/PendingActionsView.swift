import SwiftUI

/// Only actions that have not been handed over appear here. Opening a chat is never required.
struct PendingActionsView: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    let scope: PendingActionsViewScope
    var thread: String? = nil
    var name: String? = nil

    private var allowed: Bool {
        scope.allows(generation: model.accountGeneration, context: outbox.fileContext, signedIn: model.account != nil,
                     switching: model.accountBusy, hidden: model.hidden)
    }
    private var actions: [PendingAction] {
        guard allowed else { return [] }
        return thread.map { outbox.waitingActions(in: $0) } ?? outbox.pendingActions
    }

    var body: some View {
        NavigationStack {
            List {
                if allowed && scene == .active {
                    if actions.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            Label("No queued actions", systemImage: "checkmark.circle").font(.headline)
                            Text("Actions leave this list when sending starts, or when they are cancelled or expire.")
                                .font(.subheadline).foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 2)
                    } else {
                        if !model.sendingAllowed {
                            Label("Sending is off. You can still cancel queued actions.", systemImage: "pause.circle")
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                        ForEach(PendingActionsViewState.groups(actions)) { group in
                            Section {
                                ForEach(group.actions) { action in row(action) }
                            } header: {
                                Text(chatName(group.id))
                            } footer: {
                                if thread == nil && model.chats.first(where: { $0.id == group.id }) == nil {
                                    Text("This chat is not in your current chat list. You can still cancel its queued actions.")
                                }
                            }
                        }
                    }
                    Section { Text(PendingActionsViewState.lifetime).font(.footnote).foregroundStyle(.secondary) }
                } else {
                    Text("Queued actions are unavailable.").foregroundStyle(.secondary)
                }
            }
            .pigeonGroups()
            .navigationTitle("Queued actions").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .tint(Color.pigeon).privacySensitive()
        .onChange(of: allowed) { if !$0 { dismiss() } }
        .onAppear { if !allowed { dismiss() } }
    }

    private func chatName(_ id: String) -> String {
        if thread == id, let name, !name.isEmpty { return name }
        return model.chats.first { $0.id == id }.flatMap { $0.name.isEmpty ? nil : $0.name } ?? "Chat not in your list"
    }

    private func row(_ action: PendingAction) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Label(PendingActionsViewState.label(action), systemImage: PendingActionsViewState.icon(action)).font(.headline)
            Text(PendingActionsViewState.detail(action)).font(.subheadline).lineLimit(3)
            Text(action.at, format: .dateTime.month(.abbreviated).day().hour().minute())
                .font(.caption).foregroundStyle(.secondary)
            PigeonLine {
                Text(PendingActionsViewState.status(sendingAllowed: model.sendingAllowed)).font(.caption).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                PendingActionCancelButton(action: action, scope: scope)
            }
        }
        .pigeonPhotoRow().accessibilityElement(children: .contain)
        .accessibilityIdentifier("pending-action-" + action.id.uuidString)
    }
}

/// A compact entry for changes to saved messages; attachments keep their existing pending rows.
struct PendingActionsChatStatus: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    let thread: String
    let show: () -> Void

    var body: some View {
        let actions = PendingActionsViewState.changes(outbox.waitingActions(in: thread))
        if let first = actions.first {
            let scope = PendingActionsViewScope(generation: model.accountGeneration, context: outbox.fileContext)
            PigeonLine {
                Button(action: show) {
                    HStack(spacing: 8) {
                        Image(systemName: "clock").accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(actions.count == 1 ? PendingActionsViewState.label(first) + " queued" : "\(actions.count) changes queued")
                                .font(.footnote.weight(.medium))
                            Text(PendingActionsViewState.status(sendingAllowed: model.sendingAllowed)).font(.caption2).foregroundStyle(.secondary)
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").font(.caption).accessibilityHidden(true)
                    }
                    .frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain).accessibilityHint("Shows queued actions and cancellation options.")
                .accessibilityIdentifier("chat-pending-actions")
                if actions.count == 1 { PendingActionCancelButton(action: first, scope: scope) }
            }
            .padding(.horizontal, 16).padding(.vertical, 2).background(.bar)
        }
    }
}

/// A stale button may only attempt removal from the waiting queue, never cancel a handed-over action.
struct PendingActionCancelButton: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.scenePhase) private var scene
    let action: PendingAction
    let scope: PendingActionsViewScope

    private var allowed: Bool {
        scene == .active && scope.allows(generation: model.accountGeneration, context: outbox.fileContext,
                                        signedIn: model.account != nil, switching: model.accountBusy, hidden: model.hidden)
    }

    var body: some View {
        Button(role: .destructive) {
            guard allowed else { return }
            if !outbox.cancelAction(action.id) { Toast.say("This action is no longer waiting.") }
        } label: { Text("Cancel").font(.footnote).frame(minWidth: 44, minHeight: 44) }
        .buttonStyle(.borderless)
        .disabled(!allowed || !outbox.pendingActions.contains { $0.id == action.id })
        .accessibilityLabel("Cancel queued " + PendingActionsViewState.label(action).lowercased())
        .accessibilityHint("Prevents this queued action from being sent.")
        .accessibilityIdentifier("pending-action-cancel-" + action.id.uuidString)
    }
}
