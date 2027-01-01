import SwiftUI

/// Android's held, locked and review controls, with named buttons for the tap recording path.
struct VoiceRecordBar: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dynamicTypeSize) private var typeSize
    @ObservedObject var recorder: Recorder
    let accent: Color
    let ink: Color
    let play: () -> Void
    let send: () -> Void
    @AccessibilityFocusState private var focused: Bool

    var body: some View {
        let timeline = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: 6))
        let hints = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(spacing: 8))
        VStack(spacing: 3) {
            HStack(spacing: 4) {
                Button { recorder.discard() } label: { symbol("trash.fill") }
                    .foregroundStyle(recorder.cancelling ? Color.red : accent)
                    .accessibilityLabel("Delete recording")
                    .accessibilityIdentifier("voice-record-discard")
                HStack(spacing: 6) {
                    if recorder.pending {
                        ProgressView().tint(ink).frame(width: 44, height: 44)
                    } else if !recorder.holding {
                        Button {
                            if recorder.reviewing {
                                guard !model.hidden, !model.accountBusy, !model.calls.active else { return }
                                play()
                            } else { recorder.stop() }
                        } label: {
                            symbol(recorder.reviewing ? (recorder.playing ? "pause.fill" : "play.fill") : "stop.fill")
                        }
                        .accessibilityLabel(recorder.reviewing ? (recorder.playing ? "Pause recording" : "Play recording") : "Stop recording")
                        .accessibilityIdentifier(recorder.reviewing ? "voice-record-play" : "voice-record-stop")
                        .accessibilityFocused($focused)
                    } else {
                        Image(systemName: recorder.cancelling ? "trash" : "mic.fill").font(.system(size: 16))
                            .frame(width: 24).accessibilityHidden(true)
                    }
                    timeline {
                        Bars(bars: recorder.reviewing ? Recorder.bars(recorder.levels) : Array(recorder.levels.suffix(60)),
                             part: recorder.reviewing ? (recorder.seconds > 0 ? recorder.position / recorder.seconds : 0) : 1,
                             color: ink, seek: recorder.reviewing ? { recorder.seek($0) } : nil,
                             duration: recorder.seconds, accessibilityName: "Recording playback position")
                            .frame(minWidth: recorder.reviewing ? 44 : 20)
                            .accessibilityIdentifier("voice-record-position")
                        Text(Words.clock(recorder.playing ? recorder.position : recorder.seconds))
                            .font(.footnote.monospacedDigit()).fixedSize().foregroundStyle(ink)
                            .accessibilityLabel("Recording duration")
                    }
                }
                .foregroundStyle(ink).padding(.leading, 4).padding(.trailing, 10).padding(.vertical, 2)
                .background(recorder.cancelling ? Color.red : accent, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
                if !recorder.holding && !recorder.pending {
                    Button(action: send) { symbol("paperplane.fill") }
                        .accessibilityLabel("Send voice message")
                        .accessibilityIdentifier("voice-record-send")
                }
            }
            if recorder.holding {
                hints {
                    Label(recorder.cancelling ? "Release to cancel" : "Slide to cancel", systemImage: recorder.cancelling ? "trash" : "arrow.backward")
                    Label("Slide up to lock", systemImage: recorder.lockProgress > 0.5 ? "lock.fill" : "lock.open")
                }
                .font(.caption2).foregroundStyle(recorder.cancelling ? Color.red : .secondary)
                .padding(.horizontal, 12).accessibilityHidden(true)
            } else if recorder.pending {
                Text("Waiting for microphone permission…").font(.caption).foregroundStyle(.secondary)
            }
        }
        .tint(accent).buttonStyle(.plain).padding(.horizontal, 8).padding(.vertical, 4)
        .accessibilityIdentifier("voice-record-bar")
        .onAppear { focused = !recorder.holding && !recorder.pending }
        .onChange(of: recorder.state.phase) { _ in focused = !recorder.holding && !recorder.pending }
        .onChange(of: recorder.holding) { held in if !held { focused = true } }
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name).font(.system(size: typeSize.isAccessibilitySize ? 24 : 20)).frame(width: 44, height: 44).contentShape(Rectangle())
    }
}
