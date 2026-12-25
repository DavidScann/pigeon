import SwiftUI

@main struct PigeonApp: App {
    @StateObject private var model = Model()
    @Environment(\.scenePhase) private var scene

    var body: some Scene {
        WindowGroup {
            Group {
                if model.account == nil { WelcomeView() } else { ChatsView() }
            }
            .environmentObject(model)
            .onChange(of: scene) { model.moved(to: $0) }
        }
    }
}
