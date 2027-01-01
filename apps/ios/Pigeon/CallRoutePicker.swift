#if os(iOS)
import SwiftUI

/// Observes the audio object itself, so route changes need no CallSession relay.
@MainActor struct CallRoutePicker: View {
    @ObservedObject var audio: CallAudio

    var body: some View {
        Menu {
            ForEach(audio.routes.choices) { route in
                Button { audio.chooseRoute(route.id) } label: {
                    Label(route.name, systemImage: audio.routes.current?.id == route.id ? "checkmark" : route.symbol)
                }
                .disabled(!route.canSelect)
            }
            Divider()
            Button { audio.chooseRoute(CallRouteChoice.systemID) } label: {
                Label("Use System Route", systemImage: "arrow.triangle.branch")
            }
            if let error = audio.routeError { Text(error) }
        } label: {
            VStack(spacing: 4) {
                Image(systemName: audio.routes.current?.symbol ?? "speaker.wave.2")
                    .font(.title3).frame(minWidth: 56, minHeight: 56)
                    .background(Color(.secondarySystemFill), in: Circle())
                Text(audio.routes.current?.name ?? "Audio").font(.caption)
                    .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            }
        }
        .buttonStyle(.plain)
        .disabled(!audio.routes.isActive || audio.routes.isInterrupted)
        .accessibilityLabel("Call audio route")
        .accessibilityValue(audio.routes.isInterrupted ? "Interrupted" : audio.routes.current?.name ?? "Unavailable")
        .accessibilityHint(audio.routeError ?? "Choose the speaker, iPhone, or a connected call headset.")
        .accessibilityIdentifier("call-audio-route")
        .alert("Audio route unavailable", isPresented: Binding(
            get: { audio.routeError != nil },
            set: { if !$0 { audio.clearRouteError() } }
        )) {
            Button("OK", role: .cancel) { audio.clearRouteError() }
        } message: {
            Text(audio.routeError ?? "Choose another available audio device.")
        }
    }
}
#endif
