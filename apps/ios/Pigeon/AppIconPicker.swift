import SwiftUI

/// The system owns the choice across launches and account switches.
struct AppIconPicker: View {
    @Environment(\.scenePhase) private var scene
    @State private var selected = UIApplication.shared.alternateIconName ?? "Pigeon"
    @State private var changing = false
    @State private var failed = false

    var body: some View {
        if UIApplication.shared.supportsAlternateIcons {
            Picker("App icon", selection: Binding(get: { selected }, set: { change($0) })) {
                Text("Pigeon").tag("Pigeon")
                Text("Outline").tag("Outline")
            }
            .pickerStyle(.navigationLink)
            .disabled(changing)
            .onChange(of: scene) { phase in
                if phase == .active { selected = UIApplication.shared.alternateIconName ?? "Pigeon" }
            }
            .alert("Couldn’t change the app icon", isPresented: $failed) { Button("OK", role: .cancel) {} }
        }
    }

    private func change(_ name: String) {
        guard !changing, name != selected, scene == .active else { return }
        changing = true
        Task { @MainActor in
            defer { changing = false }
            do {
                try await UIApplication.shared.setAlternateIconName(name == "Pigeon" ? nil : name)
                selected = UIApplication.shared.alternateIconName ?? "Pigeon"
            } catch { failed = true }
        }
    }
}
