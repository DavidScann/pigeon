import SwiftUI

struct ReadRetry: View {
    let title: String
    let action: () async -> Void
    @State private var working = false

    var body: some View {
        PigeonLine {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.circle").foregroundStyle(.orange).accessibilityHidden(true)
                Text(title).font(.subheadline).foregroundStyle(.primary).frame(maxWidth: .infinity, alignment: .leading)
                if working { ProgressView() }
            }
            Button {
                working = true
                Task { await action(); working = false }
            } label: {
                Text("Retry").frame(minWidth: 44, minHeight: 32)
            }
            .buttonStyle(.bordered).buttonBorderShape(.capsule).disabled(working)
        }
        .frame(minHeight: 44)
    }
}
