import SwiftUI

struct PresenceBadge: View {
    let contact: RecentContact

    var body: some View {
        Group {
            if contact.minutes == 0 {
                Circle().fill(Color(red: 0.17, green: 0.73, blue: 0.32)).frame(width: 15, height: 15)
            } else {
                Text("\(contact.minutes)m").font(.caption2.bold().monospacedDigit())
                    .foregroundStyle(Color(.systemBackground))
                    .padding(.horizontal, 5).padding(.vertical, 2)
                    .background(Color.primary.opacity(0.86), in: Capsule())
            }
        }
        .fixedSize().padding(2).background(Color(.systemBackground), in: Capsule())
        .accessibilityHidden(true)
    }
}

struct RecentContactView: View {
    @EnvironmentObject private var model: Model
    let contact: RecentContact
    var inTray = false

    var body: some View {
        Button { model.way.append(.chat(contact.chat.listSpot)) } label: {
            VStack(spacing: inTray ? 5 : 4) {
                if inTray { Color.clear.frame(width: 1, height: 47).accessibilityHidden(true) }
                Face(chat: contact.chat.id, name: contact.chat.name, size: inTray ? 50 : 58)
                    .padding(inTray ? 4 : 0)
                    .overlay(alignment: .bottomTrailing) { PresenceBadge(contact: contact) }
                Text(contact.chat.name.split(separator: " ").first.map(String.init) ?? contact.chat.name)
                    .font(.caption).foregroundStyle(.primary).lineLimit(1).frame(width: inTray ? 82 : 66)
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(contact.chat.name), \(contact.spoken)")
        .accessibilityHint("Open chat")
        .accessibilityIdentifier("active.chat." + contact.chat.id)
    }
}
