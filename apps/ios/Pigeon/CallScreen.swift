import SwiftUI

@MainActor struct CallScreen: View {
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls
    @State private var adding = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 22) {
                    Image(systemName: call.group ? "person.3.fill" : "person.crop.circle.fill")
                        .font(.system(size: 64)).foregroundStyle(Color.pigeon).accessibilityHidden(true)
                    VStack(spacing: 6) {
                        Text(call.title).font(.title2.bold()).multilineTextAlignment(.center)
                        Text(call.phase.words).foregroundStyle(.secondary).accessibilityIdentifier("call-status")
                        if let at = call.connectedAt, !call.phase.ended {
                            Text(at, style: .timer).font(.body.monospacedDigit()).accessibilityLabel("Call duration")
                        }
                        if call.group { Text("Group audio call").font(.footnote).foregroundStyle(.secondary) }
                    }
                    if !call.group, call.canControl, call.camera || call.remoteCamera || call.offeredVideo {
                        CallVideoView(video: call.video)
                            .frame(maxWidth: .infinity).frame(height: 260)
                            .background(Color.black, in: RoundedRectangle(cornerRadius: 18))
                            .clipShape(RoundedRectangle(cornerRadius: 18))
                    }
                    if let notice = call.notice { Text(notice).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center) }
                    if call.phase.ended { ended }
                    else if call.incoming && !call.accepted { incoming }
                    else { controls }
                    if call.group, !call.phase.ended { participants }
                }
                .padding(24).frame(maxWidth: 620).frame(maxWidth: .infinity)
            }
            .background(Color(.systemBackground))
            .navigationTitle(call.offeredVideo && !call.group ? "Video call" : "Audio call")
            .navigationBarTitleDisplayMode(.inline)
        }
        .sheet(isPresented: $adding) { CallInvite(call: call, calls: calls) }
        .interactiveDismissDisabled()
        .privacySensitive()
        .accessibilityIdentifier("call-screen")
    }

    private var incoming: some View {
        VStack(spacing: 12) {
            if call.supported {
                Button { Task { await calls.answer(call, camera: false) } } label: {
                    Label(call.offeredVideo ? "Answer with audio" : "Answer", systemImage: "phone.fill").frame(maxWidth: .infinity)
                }.buttonStyle(.borderedProminent).tint(.green).disabled(call.answering)
                if call.offeredVideo && !call.group {
                    Button { Task { await calls.answer(call, camera: true) } } label: {
                        Label("Answer with camera", systemImage: "video.fill").frame(maxWidth: .infinity)
                    }.buttonStyle(.bordered).disabled(call.answering)
                }
                if call.group && call.offeredVideo {
                    Button("Answer in Messenger") { Task { await calls.external() } }.disabled(call.answering)
                }
                Text("Your microphone turns on only when you answer. Camera stays off unless you choose it.")
                    .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            } else {
                Button("Open Messenger") { Task { await calls.external() } }.buttonStyle(.borderedProminent)
            }
            Button(role: .destructive) { calls.end(call) } label: { Label("Decline", systemImage: "phone.down.fill") }.buttonStyle(.bordered)
            if call.answering { ProgressView("Answering…") }
        }
    }

    private var controls: some View {
        VStack(spacing: 18) {
            HStack(alignment: .top, spacing: 24) {
                control(call.muted ? "Unmute" : "Mute", call.muted ? "mic.slash.fill" : "mic.fill", on: call.muted) { calls.mute(call) }
                control("Speaker", call.speaker ? "speaker.wave.3.fill" : "speaker.fill", on: call.speaker) { calls.speaker(call) }
                if !call.group {
                    control("Camera", call.camera ? "video.fill" : "video.slash.fill", on: call.camera) { Task { await calls.camera(call) } }
                }
            }
            .disabled(!call.canControl)
            if call.camera && !call.group {
                Button { call.video.flip() } label: { Label("Flip camera", systemImage: "arrow.triangle.2.circlepath.camera") }
                    .disabled(!call.canControl)
            }
            Button(role: .destructive) { calls.end(call) } label: {
                Label("End call", systemImage: "phone.down.fill").frame(minWidth: 140)
            }.buttonStyle(.borderedProminent).tint(.red)
        }
    }

    private func control(_ label: String, _ icon: String, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 7) {
                Image(systemName: icon).font(.title3).frame(width: 56, height: 56)
                    .background(on ? Color.pigeon.opacity(0.2) : Color(.secondarySystemFill), in: Circle())
                Text(label).font(.caption)
            }
        }
        .buttonStyle(.plain).accessibilityLabel(label).accessibilityValue(on ? "On" : "Off")
    }

    private var ended: some View {
        VStack(spacing: 14) {
            Button("Done") { calls.dismiss() }.buttonStyle(.borderedProminent)
            Button("Open Messenger") { Task { await calls.external() } }.buttonStyle(.bordered)
            Text("Choose this chat in Messenger to call there.").font(.footnote).foregroundStyle(.secondary)
        }
    }

    private var participants: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("People").font(.headline)
                Spacer()
                Button { adding = true } label: { Label("Ring people", systemImage: "person.badge.plus") }
                    .disabled(!call.canControl || call.candidates.isEmpty)
            }
            Label(call.muted ? "You · Muted" : "You", systemImage: call.muted ? "mic.slash" : "person.fill")
            ForEach(call.participants) { person in
                HStack {
                    Text(person.name)
                    Spacer()
                    if person.ringing { Text("Ringing…").font(.footnote).foregroundStyle(.secondary) }
                    else if person.muted { Image(systemName: "mic.slash.fill").accessibilityLabel("Muted") }
                }
            }
            if call.participants.isEmpty { Text("Waiting for others to join").foregroundStyle(.secondary).font(.footnote) }
        }
        .padding(18).background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 18))
    }
}

@MainActor private struct CallInvite: View {
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls
    @Environment(\.dismiss) private var dismiss
    @State private var chosen: Set<String> = []
    @State private var asked: Question?

    var body: some View {
        NavigationStack {
            List(call.candidates) { person in
                Button {
                    if !chosen.insert(person.id).inserted { chosen.remove(person.id) }
                } label: {
                    HStack {
                        Text(person.shown).foregroundStyle(.primary)
                        Spacer()
                        Image(systemName: chosen.contains(person.id) ? "checkmark.circle.fill" : "circle").foregroundStyle(Color.pigeon)
                    }
                }
                .accessibilityValue(chosen.contains(person.id) ? "Selected" : "Not selected")
            }
            .navigationTitle("Ring people")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Ring") {
                        let people = Array(chosen)
                        asked = Question(title: "Ring these people?", text: "Ring \(people.count) selected group \(people.count == 1 ? "member" : "members") for this call?", button: "Ring") {
                            await calls.invite(call, people: people)
                            dismiss()
                        }
                    }.disabled(chosen.isEmpty || chosen.count > 50 || !call.canControl)
                }
            }
            .asking($asked)
        }
    }
}

@MainActor private struct CallPresentation: ViewModifier {
    @ObservedObject var calls: Calls
    func body(content: Content) -> some View {
        content.fullScreenCover(item: Binding { calls.current } set: { if $0 == nil { calls.dismiss() } }) { call in
            CallPrivacyCover(call: call, calls: calls)
        }
    }
}

@MainActor private struct CallPrivacyCover: View {
    @EnvironmentObject private var model: Model
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls

    var body: some View {
        Group {
            if model.hidden {
                VStack(spacing: 20) {
                    Label("Unlock Pigeon to view this call", systemImage: "lock.fill")
                    Button("End call", role: .destructive) { calls.end(call); calls.dismiss() }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(.systemBackground))
            } else { CallScreen(call: call, calls: calls) }
        }
        .interactiveDismissDisabled()
        .privacySensitive()
        .onChange(of: model.hidden) { hidden in if hidden { calls.backgrounded() } }
    }
}

extension View {
    /// Install once on the signed-in root, after its environment objects.
    @MainActor func callPresentation(_ calls: Calls) -> some View { modifier(CallPresentation(calls: calls)) }
}
