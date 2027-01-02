import SwiftUI

// A text row needs the current account boundary without observing every presence tick.
private struct TextAccountGeneration: EnvironmentKey { static let defaultValue = 0 }
extension EnvironmentValues {
    var textAccountGeneration: Int {
        get { self[TextAccountGeneration.self] }
        set { self[TextAccountGeneration.self] = newValue }
    }
}

@main struct PigeonApp: App {
    @UIApplicationDelegateAdaptor(ChatShortcutsAppDelegate.self) private var shortcutsDelegate
    @StateObject private var model = Model.shared
    @StateObject private var lock = Lock()
    @State private var chooserLocked = Choice.on(Choice.lock) && Vault.read(.session) == nil
    @Environment(\.scenePhase) private var scene
    @AppStorage(Choice.dark) private var dark = 0

    init() { Notices.ready() }

    var body: some Scene {
        WindowGroup {
            Group { if model.opening { Color(.systemBackground).ignoresSafeArea() } else if model.account != nil { Home() } else { WelcomeView() } }
                .id(model.accountGeneration)
                .callPresentation(model.calls)
                .callMediaProtection(model.calls)
                .callFeedback(model.calls, model: model, locked: lock.locked || chooserLocked)
                .environmentObject(model)
                .environment(\.textAccountGeneration, model.accountGeneration)
                .environmentObject(model.restore)
                .environmentObject(model.outbox)
                .environmentObject(model.faces)
                .environmentObject(model.media)
                .environmentObject(model.keep)
                .environmentObject(model.looks)
                .environmentObject(model.player)
                .preferredColorScheme(dark == 1 ? .dark : dark == 2 ? .light : nil)
                .disabled(model.accountBusy)
                .overlay { if model.accountBusy { ProgressView("Changing account…").padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12)) } }
                .opacity(lock.locked || chooserLocked ? 0 : 1)
                .overlay {
                    if chooserLocked {
                        AccountUnlockView {
                            if await Lock.passed("Unlock Pigeon") { chooserLocked = false; model.hidden = lock.locked }
                        }
                    }
                }
                .alert("Account change", isPresented: Binding { model.accountError != nil } set: { if !$0 { model.accountError = nil } }) {
                    Button("OK") { model.accountError = nil }
                } message: { Text(model.accountError ?? "") }
                .onAppear {
                    IncomingShare.prepare()
                    lock.moved(to: scene, signedIn: model.account != nil || !model.savedAccounts.isEmpty)
                    model.hidden = lock.locked || chooserLocked
                    model.shareReady = scene == .active
                    ChatShortcuts.refresh(model)
                }
                .onChange(of: lock.locked) { model.hidden = $0 || chooserLocked }
                .onChange(of: model.account) { _ in lock.moved(to: scene, signedIn: model.account != nil || !model.savedAccounts.isEmpty) }
                .onChange(of: scene) { phase in
                    lock.moved(to: phase, signedIn: model.account != nil || !model.savedAccounts.isEmpty)
                    model.hidden = lock.locked || chooserLocked
                    model.shareReady = phase == .active
                    model.moved(to: phase)
                    ChatShortcuts.refresh(model)
                }
                .onOpenURL { url in
                    guard !model.hidden, !model.accountBusy else { return }
                    if url.isFileURL { Task { await ShareIntake.document(url) } }
                    else { _ = model.follow(url) }
                }
        }
        .backgroundTask(.appRefresh(Notices.task)) { await Model.shared.refresh() }
    }
}

private struct Home: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        NavigationStack(path: $model.path) {
            ChatsView().navigationDestination(for: Page.self) { PageView(page: $0) }
        }
        .tint(Color.pigeon)
        // Links to chats and groups stay in the app.
        .environment(\.openURL, OpenURLAction { model.follow($0) ? .handled : .systemAction })
        .sheet(item: $model.recipient) { NewMessage(recipient: $0) }
        .sheet(isPresented: $model.incomingCompose) { NewMessage() }
        .sheet(item: $model.invited) { JoinView(invite: $0) }
        .sheet(item: $model.given) { ShareReview($0) }
    }
}
