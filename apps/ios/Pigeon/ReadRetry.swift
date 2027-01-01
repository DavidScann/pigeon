import SwiftUI

struct ReadRetry: View {
    let title: String
    let action: () async -> Void
    @State private var working = false

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.circle").foregroundStyle(.orange).accessibilityHidden(true)
            Text(title).font(.subheadline).foregroundStyle(.primary).frame(maxWidth: .infinity, alignment: .leading)
            if working { ProgressView() }
            Button("Retry") {
                working = true
                Task { await action(); working = false }
            }.buttonStyle(.bordered).buttonBorderShape(.capsule).disabled(working)
        }
        .frame(minHeight: 48)
    }
}
