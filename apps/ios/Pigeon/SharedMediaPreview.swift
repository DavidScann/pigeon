import QuickLook
import SwiftUI

/// SwiftUI owns dismissal, so a withdrawn item, lock, or account change cannot leave a UIKit preview up.
struct SharedMediaPreview: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    let opened: SharedMediaOpened
    let current: () -> Bool
    let validate: () async -> Bool
    @State private var allowed = false
    private struct Check: Hashable { let revision, generation: Int; let hidden, busy: Bool; let session: Int? }

    var body: some View {
        NavigationStack {
            Group {
                if allowed && current(), let file = opened.file, file.isFileURL {
                    if QLPreviewController.canPreview(file as NSURL) { SharedMediaQuickLook(file: file) }
                    else {
                        ScrollView {
                            VStack(spacing: 12) {
                                Text("No preview available").foregroundStyle(.secondary)
                                ShareLink(item: file) {
                                    Label("Share file", systemImage: "square.and.arrow.up").frame(minHeight: 44)
                                }
                            }
                            .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 16).padding(.vertical, 12)
                            .frame(maxWidth: 560).frame(maxWidth: .infinity)
                        }
                    }
                } else { ProgressView() }
            }
            .navigationTitle(opened.file?.lastPathComponent ?? "File").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .task(id: Check(revision: model.revision, generation: model.accountGeneration, hidden: model.hidden, busy: model.accountBusy, session: model.session)) {
            allowed = false
            guard current() else { dismiss(); return }
            let valid = await validate()
            guard !Task.isCancelled else { return }
            guard valid, current() else { dismiss(); return }
            allowed = true
        }
        .onChange(of: current()) { valid in if !valid { allowed = false; dismiss() } }
    }
}

private struct SharedMediaQuickLook: UIViewControllerRepresentable {
    let file: URL

    final class Source: NSObject, QLPreviewControllerDataSource {
        let file: URL
        init(_ file: URL) { self.file = file }
        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { file as NSURL }
    }

    func makeCoordinator() -> Source { Source(file) }
    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }
    func updateUIViewController(_ controller: QLPreviewController, context: Context) {}
    static func dismantleUIViewController(_ controller: QLPreviewController, coordinator: Source) { controller.dataSource = nil }
}
