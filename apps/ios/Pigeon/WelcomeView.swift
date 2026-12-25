import SwiftUI

struct WelcomeView: View {
    /// The public repository. Empty until it is public.
    private static let source = ""
    @State private var signingIn = false
    @ScaledMetric private var bird = 104.0

    var body: some View {
        GeometryReader { space in
            ScrollView {
                VStack(spacing: 0) {
                    Spacer(minLength: 40)
                    Bird().frame(width: bird, height: bird)
                    Text("Pigeon").font(.largeTitle.bold()).padding(.top, 20).accessibilityAddTraits(.isHeader)
                    Text("As light as an avian messenger. Get it?").foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.top, 6)
                    Spacer(minLength: 60)
                    Spacer()
                    Button { signingIn = true } label: {
                        Text("Log in with Facebook").font(.headline).frame(maxWidth: .infinity).padding(.vertical, 8)
                    }
                    .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(Color.pigeon)
                    note.font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.top, 16)
                }
                .padding(24)
                .frame(maxWidth: 480)
                .frame(maxWidth: .infinity, minHeight: space.size.height)
            }
        }
        .sheet(isPresented: $signingIn) { LoginSheet() }
    }

    @ViewBuilder private var note: some View {
        let promise = "Pigeon does not see or store your credentials."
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

extension Color {
    static let pigeon = Color(red: 0, green: 100 / 255, blue: 224 / 255)
}
