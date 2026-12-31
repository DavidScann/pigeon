import SwiftUI

/// Unread, folders and destination pickers all use the same saved thread cursor.
struct ChatPages<Content: View>: View {
    @EnvironmentObject private var model: Model
    @StateObject private var pages = SearchPages()
    let list: Lists
    var query = ""
    var title: String? = nil
    var empty: String?
    @ViewBuilder let content: (Chat) -> Content

    private var key: SearchKey? {
        guard let account = model.account, !model.accountBusy, !model.hidden else { return nil }
        return SearchKey(account: account, inbox: model.inbox, thread: list.rawValue, query: SearchKey.words(query),
                         generation: model.accountGeneration, session: nil, tab: nil, encrypted: false)
    }

    private struct Load: Hashable { let key: SearchKey?; let revision: Int }

    var body: some View {
        let current = key
        Section {
            if let current, pages.shows(current) {
                ForEach(pages.rows.map { Chat($0, me: current.account) }) { chat in content(chat) }
                if pages.busy { ProgressView().frame(maxWidth: .infinity) }
                else if pages.failed { Button("Couldn’t load chats. Try again.") { pages.retry() } }
                else if pages.cursor != nil { Button("More chats") { pages.next() } }
                else if pages.loaded && pages.rows.isEmpty, let empty { Text(empty).foregroundStyle(.secondary) }
            }
            else if current != nil { ProgressView().frame(maxWidth: .infinity) }
        } header: { if let title { Text(title) } }
        .task(id: Load(key: current, revision: query.isEmpty ? model.revision : 0)) {
            guard let current else { pages.clear(); return }
            let owner = model
            let active = { [weak owner] in
                guard let owner else { return false }
                return owner.isCurrentAccount(current.generation) && owner.account == current.account && !owner.hidden
            }
            let bridge = SearchBridge(current: active, online: { false }, ask: { _, fields, _ in
                guard active() else { throw CancellationError() }
                var request: Row = ["op": "threads", "inbox": current.inbox, "account": current.account,
                                    "list": current.thread, "limit": 40]
                request["cursor"] = fields["cursor"]
                if !current.query.isEmpty { request["query"] = current.query }
                return try await Engine.ask(request)
            }, close: { _, _, _ in })
            guard !Task.isCancelled else { return }
            await pages.refresh(current, bridge)
        }
    }
}
