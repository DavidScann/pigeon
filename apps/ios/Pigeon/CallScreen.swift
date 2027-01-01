import SwiftUI

@MainActor struct CallScreen: View {
    @EnvironmentObject private var model: Model
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls
    @State private var adding = false
    @State private var headerHeight: CGFloat = 110
    @State private var controlsHeight: CGFloat = 200

    var body: some View {
        NavigationStack {
            Group {
                if !call.group, call.canControl, call.camera || call.remoteCamera || call.offeredVideo { videoStage }
                else { audioStage }
            }
            .background(Color(.systemBackground))
            .navigationTitle(call.offeredVideo && !call.group ? "Video call" : "Audio call")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if call.accepted, !call.phase.ended {
                    ToolbarItem(placement: .navigationBarLeading) {
                        Button { calls.minimize(call) } label: { Label("Minimize call", systemImage: "chevron.down") }
                            .accessibilityIdentifier("call-minimize")
                    }
                }
            }
        }
        .sheet(isPresented: $adding) { CallInvite(call: call, calls: calls) }
        .onChange(of: call.phase.ended) { if $0 { adding = false } }
        .interactiveDismissDisabled()
        .privacySensitive()
        .accessibilityIdentifier("call-screen")
    }

    private var identity: some View {
        VStack(spacing: 6) {
            Text(call.title).font(.title2.bold()).multilineTextAlignment(.center)
            Text(call.phase.words).foregroundStyle(.secondary).accessibilityIdentifier("call-status")
            if let at = call.connectedAt, !call.phase.ended {
                Text(at, style: .timer).font(.body.monospacedDigit()).accessibilityLabel("Call duration")
            }
            if call.group { Text("Group audio call").font(.footnote).foregroundStyle(.secondary) }
        }
    }

    private var waiting: some View {
        Group {
            if calls.waiting != nil {
                Label("Another incoming call · Your current call stays connected", systemImage: "phone.badge.waveform")
                    .font(.footnote).foregroundStyle(.secondary)
                    .accessibilityIdentifier("call-waiting")
            }
        }
    }

    private var videoStage: some View {
        GeometryReader { geometry in
            ZStack {
                CallVideoView(video: call.video)
                    .callStageInsets(EdgeInsets(top: headerHeight + 16, leading: 0, bottom: controlsHeight + 16, trailing: 0))
                    .callStageLocked(model.hidden)
                    .frame(width: geometry.size.width, height: geometry.size.height)
                VStack(spacing: 0) {
                    identity.padding(14).frame(maxWidth: .infinity)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                        .background(height(CallHeaderHeight.self))
                    Spacer(minLength: 12)
                    VStack(spacing: 12) {
                        waiting
                        if let notice = call.notice { Text(notice).font(.footnote).foregroundStyle(.secondary) }
                        controls
                    }
                    .padding(14).frame(maxWidth: .infinity)
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                    .background(height(CallControlsHeight.self))
                }
                .padding(16)
            }
            .onPreferenceChange(CallHeaderHeight.self) { headerHeight = $0 }
            .onPreferenceChange(CallControlsHeight.self) { controlsHeight = $0 }
        }
    }

    private func height<Key: PreferenceKey>(_ key: Key.Type) -> some View where Key.Value == CGFloat {
        GeometryReader { geometry in Color.clear.preference(key: key, value: geometry.size.height) }
    }

    private var audioStage: some View {
        ScrollView {
            VStack(spacing: 22) {
                Image(systemName: call.group ? "person.3.fill" : "person.crop.circle.fill")
                    .font(.system(size: 64)).foregroundStyle(Color.pigeon).accessibilityHidden(true)
                identity
                waiting
                if let notice = call.notice { Text(notice).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center) }
                if call.phase.ended { ended }
                else if call.incoming && !call.accepted { incoming }
                else { controls }
                if call.group, !call.phase.ended { participants }
            }
            .padding(24).frame(maxWidth: 620).frame(maxWidth: .infinity)
        }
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
                CallRoutePicker(audio: call.audio)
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
                    .disabled(!call.canInvite)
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
    @EnvironmentObject private var model: Model
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls
    @Environment(\.dismiss) private var dismiss
    @State private var selection = CallInviteSelection()
    @State private var query = ""
    @State private var asked: Question?
    private var eligible: [String] { call.candidates.map(\.id) }
    private var matches: [Info.Member] { call.candidates.filter { CallInvitePolicy.matches(query, name: $0.name, nickname: $0.nickname) } }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack {
                        Text("\(selection.chosen.count) selected · \(eligible.count) eligible")
                        Spacer()
                        Button("Clear") { selection.clear() }.disabled(selection.chosen.isEmpty)
                    }
                    Button("Select all eligible") { selection.selectAll(eligible: eligible) }
                        .disabled(eligible.isEmpty || eligible.count > CallInvitePolicy.limit || !call.canInvite)
                    Button("Ring everyone…") { confirm(people: eligible, everyone: true) }
                        .disabled(eligible.isEmpty || eligible.count > CallInvitePolicy.limit || !call.canInvite)
                } footer: {
                    Text(eligible.count > CallInvitePolicy.limit
                         ? "Choose up to 50 eligible people. Ring everyone is unavailable for a larger group."
                         : "Select all includes eligible people outside this search. Nobody rings until you confirm.")
                }
                Section {
                    ForEach(matches) { person in
                        Button { selection.toggle(person.id, eligible: eligible) } label: {
                            HStack {
                                Text(person.shown).foregroundStyle(.primary)
                                Spacer()
                                Image(systemName: selection.chosen.contains(person.id) ? "checkmark.circle.fill" : "circle").foregroundStyle(Color.pigeon)
                            }
                        }
                        .disabled(!call.canInvite || !selection.chosen.contains(person.id) && selection.chosen.count >= CallInvitePolicy.limit)
                        .accessibilityValue(selection.chosen.contains(person.id) ? "Selected" : "Not selected")
                    }
                    if matches.isEmpty { Text(eligible.isEmpty ? "Everyone eligible has joined or already been invited." : "No matching group members").foregroundStyle(.secondary) }
                }
                if let notice = call.notice { Section { Text(notice).font(.footnote).foregroundStyle(.secondary) } }
                if call.inviting { ProgressView("Checking people and ringing…") }
                if call.refreshingInvitees { ProgressView("Refreshing group members…") }
            }
            .searchable(text: $query, prompt: "Search group members")
            .navigationTitle("Ring people")
            .task { await calls.refreshInvitees(call) }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Ring (\(selection.chosen.count))") { confirm(people: Array(selection.chosen), everyone: false) }
                        .disabled(selection.chosen.isEmpty || !call.canInvite)
                }
            }
            .onChange(of: eligible) { selection.reconcile(eligible: $0); asked = nil }
            .onChange(of: model.hidden) { if $0 { asked = nil; dismiss() } }
            .onChange(of: call.phase) { if $0 != .talking { asked = nil; dismiss() } }
            .asking($asked)
        }
    }

    private func confirm(people: [String], everyone: Bool) {
        guard let request = calls.prepareInvite(call, people: people) else { return }
        let names = request.people.compactMap { id in call.candidates.first { $0.id == id }?.shown }
        let summary = names.prefix(8).joined(separator: ", ") + (names.count > 8 ? " and \(names.count - 8) more" : "")
        asked = Question(title: everyone ? "Ring everyone eligible?" : "Ring selected people?",
                         text: "Ring \(request.people.count) group \(request.people.count == 1 ? "member" : "members") for this call?\n\n\(summary)", button: "Ring") {
            if await calls.invite(call, confirmed: request) { dismiss() }
        }
    }
}

@MainActor struct CallPrivacyCover: View {
    @EnvironmentObject private var model: Model
    @ObservedObject var call: CallSession
    @ObservedObject var calls: Calls
    var obscured = false

    var body: some View {
        Group {
            if model.hidden || obscured {
                VStack(spacing: 20) {
                    Label("Unlock Pigeon to view this call", systemImage: "lock.fill")
                    if call.accepted, !call.phase.ended { Button("Minimize call") { calls.minimize(call) } }
                    Button("End call", role: .destructive) { calls.end(call); calls.dismiss() }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(.systemBackground))
            } else { CallScreen(call: call, calls: calls) }
        }
        .interactiveDismissDisabled()
        .privacySensitive()
    }
}

private struct CallHeaderHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

private struct CallControlsHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}
