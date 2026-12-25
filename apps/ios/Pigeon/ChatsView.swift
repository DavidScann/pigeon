import SwiftUI

struct ChatsView: View {
    @EnvironmentObject private var model: Model
    @State private var path: [Chat] = []
    @State private var query = ""
    @State private var found: [Chat] = []
    @State private var settings = false

    var body: some View {
        NavigationStack(path: $path) {
            List {
                if let notice = model.notice {
                    Text(notice).font(.footnote).foregroundStyle(.secondary).listRowSeparator(.hidden)
                }
                ForEach(query.isEmpty ? model.chats : found) { chat in
                    NavigationLink(value: chat) { ChatRow(chat: chat) }
                        .task { if query.isEmpty { await model.moreChats(after: chat) } }
                }
            }
            .listStyle(.plain)
            .overlay {
                if query.isEmpty && !model.loaded { ProgressView() }
                else if (query.isEmpty ? model.chats : found).isEmpty {
                    Text(query.isEmpty ? "No chats yet" : "No chats found").foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Chats")
            .searchable(text: $query, prompt: "Search chats")
            .task(id: query) {
                let text = query.trimmingCharacters(in: .whitespacesAndNewlines)
                let rows = text.isEmpty ? [] : await model.search(text)
                if !Task.isCancelled { found = rows }
            }
            .toolbar {
                ToolbarItem(placement: .navigationBarTrailing) {
                    Button { settings = true } label: { Image(systemName: "gearshape") }.accessibilityLabel("Settings")
                }
            }
            .navigationDestination(for: Chat.self) { ChatView(chat: $0) }
        }
        .sheet(isPresented: $settings) { SettingsView() }
        #if DEMO
        .task(id: model.loaded) {
            if ProcessInfo.processInfo.arguments.contains("-chat"), let first = model.chats.first { path = [first] }
        }
        #endif
    }
}

private struct ChatRow: View {
    let chat: Chat

    var body: some View {
        HStack(spacing: 12) {
            Initials(name: chat.name, id: chat.id)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Text(chat.name).font(chat.unread ? .body.bold() : .body).lineLimit(1)
                    if chat.muted { Image(systemName: "bell.slash.fill").font(.caption2).foregroundStyle(.secondary) }
                    if chat.pinned { Image(systemName: "pin.fill").font(.caption2).foregroundStyle(.secondary) }
                }
                Text(line).font(.subheadline.weight(chat.unread ? .semibold : .regular))
                    .foregroundStyle(chat.unread ? .primary : .secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            if chat.unread { Circle().fill(Color.pigeon).frame(width: 10, height: 10).accessibilityLabel("Unread") }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    private var line: String {
        let time = Calendar.current.isDateInToday(chat.at) ? chat.at.formatted(date: .omitted, time: .shortened)
            : chat.at > Date().addingTimeInterval(-6 * 86_400) ? chat.at.formatted(.dateTime.weekday(.abbreviated))
            : chat.at.formatted(.dateTime.day().month(.abbreviated))
        return chat.line.isEmpty ? time : chat.line.replacingOccurrences(of: "\n", with: " ") + " · " + time
    }
}

struct Initials: View {
    let name: String, id: String
    var size = 52.0

    var body: some View {
        let tint = Color(hue: Double(id.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xffff } % 360) / 360, saturation: 0.32, brightness: 0.86)
        Text(name.split(separator: " ").prefix(2).compactMap(\.first).map(String.init).joined().uppercased())
            .font(.system(size: size * 0.36, weight: .semibold)).foregroundStyle(.black.opacity(0.75))
            .frame(width: size, height: size).background(tint, in: Circle()).accessibilityHidden(true)
    }
}
