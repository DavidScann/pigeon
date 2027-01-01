import SwiftUI

/// An account-local warning that stays visible until its drafts and settings are safe.
struct KeepWarning: View {
    @EnvironmentObject private var keep: Keep
    @Environment(\.scenePhase) private var scene

    var body: some View {
        Group {
            if let problem = keep.problem {
                PigeonLine {
                    Label(problem.message, systemImage: "exclamationmark.triangle")
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button(action: keep.retry) {
                        Text("Retry").frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                    }
                        .accessibilityLabel("Retry saving and restoring drafts and settings")
                }
                .font(.footnote).padding(.horizontal, 16).padding(.vertical, 4)
                .background(.regularMaterial)
                .accessibilityElement(children: .contain)
            }
        }
        .onChange(of: scene) { if $0 == .active { keep.retry() } }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification)) { _ in keep.retry() }
    }
}
