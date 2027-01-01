import AppIntents
import SwiftUI
import UniformTypeIdentifiers

/// Shortcuts exposes these actions to the Share Sheet without an app group or an extension.
struct ShareTextWithPigeon: AppIntent {
    static var title: LocalizedStringResource = "Share Text or Link with Pigeon"
    static var description = IntentDescription("Review text or a link in Pigeon and choose chats to send it to.")
    static var openAppWhenRun: Bool { true }
    static var authenticationPolicy: IntentAuthenticationPolicy { .requiresLocalDeviceAuthentication }
    @Parameter(title: "Text or Link") var content: String

    func perform() async throws -> some IntentResult {
        let text = content
        try await ShareIntake.receive { try IncomingShare(text: text, generation: $0) }
        return .result()
    }
}

struct ShareFilesWithPigeon: AppIntent {
    static var title: LocalizedStringResource = "Share Files with Pigeon"
    static var description = IntentDescription("Review up to 30 files in Pigeon and choose chats to send them to.")
    static var openAppWhenRun: Bool { true }
    static var authenticationPolicy: IntentAuthenticationPolicy { .requiresLocalDeviceAuthentication }
    @Parameter(title: "Files") var files: [IntentFile]
    @Parameter(title: "Caption") var caption: String?

    func perform() async throws -> some IntentResult {
        let inputs = files, words = caption
        try await ShareIntake.receive { generation in
            try IncomingShare(count: inputs.count, generation: generation, caption: words) { index in
                let input = inputs[index]
                var name = input.filename
                if (name as NSString).pathExtension.isEmpty, let ext = input.type?.preferredFilenameExtension {
                    name += "." + ext
                }
                if let url = input.fileURL { return .shortcut(url, name) }
                return .bytes(input.data, name)
            }
        }
        return .result()
    }
}

@MainActor enum ShareIntake {
    static func document(_ file: URL) async {
        do {
            try await receive { generation in try IncomingShare(count: 1, generation: generation) { _ in .document(file) } }
        } catch {
            if !Model.shared.hidden, !(error is CancellationError) { Toast.say(error.localizedDescription) }
        }
    }

    static func receive(_ stage: @escaping @Sendable (Int) throws -> IncomingShare) async throws {
        let model = Model.shared, app = UIApplication.shared
        let generation = model.accountGeneration
        // Shortcuts can activate a cold process before the saved account and lock cover are ready.
        for _ in 0..<50 {
            if model.accountBusy || model.hidden || model.accountGeneration != generation { throw IncomingShare.Failure.unavailable }
            if !model.opening && model.shareReady && app.applicationState == .active { break }
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        func ready() throws {
            try Task.checkCancellation()
            guard model.shareReady, model.isCurrentAccount(generation), !model.hidden, !model.opening,
                  !model.expired, !model.accountStorageUnavailable, app.isProtectedDataAvailable,
                  app.applicationState == .active else { throw IncomingShare.Failure.unavailable }
            guard model.given == nil, !model.incomingCompose, model.recipient == nil, model.invited == nil,
                  model.calls.presented == nil,
                  let window = app.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap(\.windows).first(where: \.isKeyWindow),
                  window.rootViewController?.presentedViewController == nil else { throw IncomingShare.Failure.busy }
        }
        try ready()
        guard model.shareImport == nil else { throw IncomingShare.Failure.busy }
        let work = Task.detached(priority: .userInitiated) { try stage(generation) }
        model.shareImport = work
        defer { if model.shareImport == work { model.shareImport = nil } }
        let draft = try await withTaskCancellationHandler(operation: { try await work.value }, onCancel: { work.cancel() })
        try ready()
        guard !work.isCancelled, model.shareImport == work else { throw CancellationError() }
        model.given = draft
    }
}
