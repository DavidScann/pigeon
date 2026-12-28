import SwiftUI

@main struct PigeonApp: App {
    @StateObject private var model = Model.shared
    @StateObject private var lock = Lock()
    @Environment(\.scenePhase) private var scene
    @AppStorage(Choice.dark) private var dark = 0

    init() { Notices.ready() }

    var body: some Scene {
        WindowGroup {
            Group { if model.account != nil { Home() } else if model.opening { Color(.systemBackground).ignoresSafeArea() } else { WelcomeView() } }
                .environmentObject(model)
                .environmentObject(model.outbox)
                .environmentObject(model.faces)
                .environmentObject(model.media)
                .environmentObject(model.keep)
                .environmentObject(model.looks)
                .environmentObject(model.player)
                .preferredColorScheme(dark == 1 ? .dark : dark == 2 ? .light : nil)
                .opacity(lock.locked ? 0 : 1)
                .onAppear { model.hidden = lock.locked; lock.moved(to: scene, signedIn: model.account != nil) }
                .onChange(of: lock.locked) { model.hidden = $0 }
                .onChange(of: scene) { phase in
                    lock.moved(to: phase, signedIn: model.account != nil)
                    model.hidden = lock.locked
                    model.moved(to: phase)
                }
                .onOpenURL { url in
                    if !url.isFileURL { _ = model.follow(url) } else if let copy = Saving.copy(url) { model.given.append(copy) }
                }
        }
        .backgroundTask(.appRefresh(Notices.task)) { await Model.shared.refresh() }
    }
}

private struct Home: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        TabView(selection: $model.tab) {
            NavigationStack(path: $model.path) { ChatsView().navigationDestination(for: Page.self) { PageView(page: $0) } }
                .tabItem { Label("Chats", systemImage: "message.fill") }.tag(0).badge(model.chats.filter { $0.unread && !$0.muted }.count)
            NavigationStack(path: $model.menu) { MenuView().navigationDestination(for: Page.self) { PageView(page: $0) } }
                .tabItem { Label("Menu", systemImage: "line.3.horizontal") }.tag(1).badge(model.requests)
        }
        .tint(Color.pigeon)
        // Links to chats and groups stay in the app.
        .environment(\.openURL, OpenURLAction { model.follow($0) ? .handled : .systemAction })
        .sheet(item: $model.invited) { JoinView(invite: $0) }
        .sheet(isPresented: Binding { !model.given.isEmpty } set: { if !$0 { model.given = [] } }) { Forward(message: nil, files: model.given) }
    }
}
