import SwiftUI

struct ChatView: View {
    @EnvironmentObject private var model: Model
    let chat: Chat
    @State private var rows: [Message] = []
    @State private var more = false
    @State private var count = 60
    @State private var kind: Int?
    @State private var text = ""
    @State private var refused = false
    @State private var sending = false

    /// The list is turned upside down, so it opens at the newest message and grows upward.
    var body: some View {
        ScrollView {
            LazyVStack(spacing: 2) {
                ForEach(model.pending.filter { $0.thread == chat.id }.reversed()) { PendingBubble(item: $0).turned() }
                ForEach(Array(rows.enumerated()), id: \.element.id) { at, message in
                    MessageRow(message: message, older: at + 1 < rows.count ? rows[at + 1] : nil,
                               newer: at > 0 ? rows[at - 1] : nil, status: at == lastOwn ? status(message) : nil)
                        .turned()
                        .onAppear { if at == rows.count - 1, more { count += 60 } }
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
        }
        .turned()
        .safeAreaInset(edge: .bottom) { composer }
        .navigationTitle(chat.name).navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                VStack(spacing: 0) {
                    Text(chat.name).font(.headline).lineLimit(1)
                    if chat.encrypted { Label("End-to-end encrypted", systemImage: "lock.fill").labelStyle(.titleAndIcon).font(.caption2).foregroundStyle(.secondary) }
                }
            }
        }
        .task(id: "\(model.revision) \(count)") { await read() }
        .alert("Not sent", isPresented: $refused) { Button("OK") {} } message: {
            Text(chat.encrypted && model.encryption != "online" ? "Encrypted chats aren’t connected. Turn them on in Settings, or wait a moment."
                 : "Pigeon isn’t connected right now. Your message is still in the box.")
        }
    }

    private var lastOwn: Int? { rows.firstIndex { $0.own && !$0.event } }

    private func status(_ message: Message) -> String? {
        message.seenBy ?? (message.seen ? "Seen" : message.delivered ? "Delivered" : "Sent")
    }

    private func read() async {
        kind = await model.sendKind(chat.id)
        guard let page = await model.messages(chat.id, count: count), !Task.isCancelled else { return }
        if page.rows != rows { rows = page.rows }
        more = page.more
        if let newest = rows.first { await model.viewed(chat.id, newest.id) }
    }

    @ViewBuilder private var composer: some View {
        if let kind, let closed = Words.closed(kind) {
            Text(closed).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .frame(maxWidth: .infinity).padding().background(.bar)
        } else {
            HStack(alignment: .bottom, spacing: 8) {
                TextField("Message", text: $text, axis: .vertical).lineLimit(1...6)
                    .padding(.horizontal, 14).padding(.vertical, 9).background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 20))
                Button(action: send) { Image(systemName: "arrow.up.circle.fill").font(.system(size: 34)) }
                    .tint(Color.pigeon).disabled(words.isEmpty || sending || kind == nil).accessibilityLabel("Send")
            }
            .padding(.horizontal, 12).padding(.vertical, 8).background(.bar)
        }
    }

    private var words: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func send() {
        let typed = text, message = words
        sending = true
        Task {
            if await model.send(message, to: chat, encrypted: kind == 2) {
                if text == typed { text = "" }
            } else { refused = true }
            sending = false
        }
    }
}

private struct MessageRow: View {
    let message: Message, older: Message?, newer: Message?, status: String?

    var body: some View {
        VStack(alignment: message.own ? .trailing : .leading, spacing: 2) {
            if older.map({ message.at.timeIntervalSince($0.at) > 3600 }) ?? true {
                Text(message.at.formatted(date: Calendar.current.isDateInToday(message.at) ? .omitted : .abbreviated, time: .shortened))
                    .font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity).padding(.vertical, 10)
            }
            if message.event {
                Text(message.text).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 4)
            } else {
                if !message.own, let name = message.senderName, older?.sender != message.sender {
                    Text(name).font(.caption).foregroundStyle(.secondary).padding(.leading, 12)
                }
                if let quoted = message.replyText {
                    Text((message.replyName.map { $0 + ": " } ?? "") + quoted).font(.footnote).foregroundStyle(.secondary).lineLimit(2)
                        .padding(.horizontal, 12).padding(.top, 4)
                }
                Bubble(text: message.text, own: message.own, quiet: message.quiet)
                    .contextMenu { Button { UIPasteboard.general.string = message.text } label: { Label("Copy", systemImage: "doc.on.doc") } }
                if let reactions = message.reactions { Text(reactions).font(.footnote).padding(.horizontal, 8) }
                if message.edited { Text("Edited").font(.caption2).foregroundStyle(.secondary).padding(.horizontal, 12) }
                if let status { Text(status).font(.caption2).foregroundStyle(.secondary).padding(.horizontal, 12) }
            }
        }
        .frame(maxWidth: .infinity, alignment: message.own ? .trailing : .leading)
        .padding(.bottom, newer?.sender == message.sender ? 0 : 8)
    }
}

private struct Bubble: View {
    let text: String, own: Bool
    var quiet = false

    var body: some View {
        Text(text).italic(quiet).foregroundStyle(quiet ? Color.secondary : own ? .white : .primary)
            .padding(.horizontal, 13).padding(.vertical, 8)
            .background {
                let shape = RoundedRectangle(cornerRadius: 18)
                if quiet { shape.strokeBorder(Color(.separator)) } else { shape.fill(own ? Color.pigeon : Color(.secondarySystemBackground)) }
            }
            .padding(own ? .leading : .trailing, 56)
    }
}

private struct PendingBubble: View {
    @EnvironmentObject private var model: Model
    let item: Model.Pending

    var body: some View {
        VStack(alignment: .trailing, spacing: 2) {
            Bubble(text: item.text, own: true).opacity(item.state == .sending ? 0.6 : 1)
            switch item.state {
            case .sending: Text("Sending…").font(.caption2).foregroundStyle(.secondary)
            case .unsure: Text("May not have been sent").font(.caption2).foregroundStyle(.orange)
            case .failed: Text("Not sent").font(.caption2).foregroundStyle(.red)
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .contextMenu {
            Button { UIPasteboard.general.string = item.text } label: { Label("Copy", systemImage: "doc.on.doc") }
            if item.state != .sending { Button(role: .destructive) { model.forget(item) } label: { Label("Remove from this screen", systemImage: "trash") } }
        }
    }
}

private extension View {
    func turned() -> some View { rotationEffect(.degrees(180)).scaleEffect(x: -1, y: 1) }
}
