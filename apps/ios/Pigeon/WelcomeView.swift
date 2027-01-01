import SwiftUI

struct WelcomeView: View {
    @EnvironmentObject private var model: Model
    /// The public repository. Empty until it is public.
    private static let source = ""
    @State private var signingIn = false
    @State private var accounts = false
    @Environment(\.verticalSizeClass) private var heightClass

    var body: some View {
        PigeonPrompt {
            let bird: CGFloat = heightClass == .compact ? 64 : 104
            Bird().frame(width: bird, height: bird)
            VStack(spacing: 4) {
                Text("Pigeon").font(.largeTitle.bold()).accessibilityAddTraits(.isHeader)
                Text("As light as an avian messenger. Get it?").foregroundStyle(.secondary)
            }
            .padding(.bottom, 12)
            if model.accountStorageUnavailable {
                Text("Your saved accounts couldn’t be opened.").foregroundStyle(.secondary)
                Button("Try again") { Task { await model.openSavedAccounts() } }.buttonStyle(.bordered).controlSize(.large)
            }
            if !model.savedAccounts.isEmpty {
                ForEach(model.savedAccounts) { entry in
                    Button { Task { _ = await model.switchAccount(entry.id) } } label: {
                        Label(entry.title, systemImage: "person.crop.circle").frame(maxWidth: .infinity)
                    }.buttonStyle(.bordered).controlSize(.large)
                }
                Button { accounts = true } label: { Text("Manage accounts").frame(minHeight: 44) }
            }
            Button { signingIn = true } label: {
                Text(model.savedAccounts.isEmpty ? "Log in with Facebook" : "Add another account")
                    .font(.headline).frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent).controlSize(.large).buttonBorderShape(.capsule).tint(Color.pigeon)
            .disabled(model.accountBusy || model.accountStorageUnavailable || model.hidden)
            note.font(.footnote).foregroundStyle(.secondary)
        }
        .sheet(isPresented: $signingIn) { LoginSheet() }
        .sheet(isPresented: $accounts) { AccountView() }
    }

    @ViewBuilder private var note: some View {
        let promise = "Pigeon does not see or store your password."
        if let url = URL(string: Self.source), !Self.source.isEmpty {
            VStack(spacing: 4) { Text(promise); Link("Here’s the source code.", destination: url) }
        } else {
            Text(promise)
        }
    }
}

/// The folded-paper pigeon. A tap makes it flap.
private struct Bird: View {
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var down = false
    @State private var flapping = false

    var body: some View {
        ZStack {
            Image("Bird").resizable()
            Image("Wing").resizable()
                .rotationEffect(.degrees(down ? -8 : 0), anchor: UnitPoint(x: 0.53, y: 0.685))
                .scaleEffect(x: 1, y: down ? 0.35 : 1, anchor: UnitPoint(x: 0.5, y: 0.685))
        }
        .offset(y: down ? -5 : 0)
        .contentShape(Rectangle())
        .onTapGesture { flap() }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Pigeon")
        .accessibilityAddTraits(.isImage)
    }

    private func flap() {
        guard !flapping, !still else { return }
        flapping = true
        Task { @MainActor in
            for _ in 0..<3 {
                withAnimation(.easeInOut(duration: 0.13)) { down = true }
                try? await Task.sleep(nanoseconds: 130_000_000)
                withAnimation(.easeInOut(duration: 0.13)) { down = false }
                try? await Task.sleep(nanoseconds: 130_000_000)
            }
            flapping = false
        }
    }
}
