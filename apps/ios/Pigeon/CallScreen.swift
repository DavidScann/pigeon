import SwiftUI

@MainActor struct CallScreen: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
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
        VStack(spacing: 4) {
            Text(call.title).font(.title2.bold()).multilineTextAlignment(.center)
            let layout = dynamicTypeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(spacing: 2)) : AnyLayout(HStackLayout(spacing: 6))
            layout {
                Text(call.phase.words).foregroundStyle(.secondary).accessibilityIdentifier("call-status")
                if let at = call.connectedAt, !call.phase.ended {
                    if !dynamicTypeSize.isAccessibilitySize { Text("·").foregroundStyle(.secondary).accessibilityHidden(true) }
                    Text(at, style: .timer).font(.body.monospacedDigit()).accessibilityLabel("Call duration")
                        .fixedSize(horizontal: !dynamicTypeSize.isAccessibilitySize, vertical: true)
                }
            }
            if call.group { Text("Group audio call").font(.footnote).foregroundStyle(.secondary) }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var waiting: some View {
        Group {
            if calls.waiting != nil {
                Label("Another incoming call · Your current call stays connected", systemImage: "phone.badge.waveform")
                    .font(.footnote).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("call-waiting")
            }
        }
    }

    private var videoStage: some View {
        GeometryReader { geometry in
            let layout = CallCompactLayout(size: geometry.size, headerHeight: headerHeight, controlsHeight: controlsHeight)
            ZStack(alignment: .trailing) {
                CallVideoView(video: call.video)
                    .callStageInsets(EdgeInsets(top: layout.reserved.top, leading: layout.reserved.leading,
                                               bottom: layout.reserved.bottom, trailing: layout.reserved.trailing))
                    .callStageLocked(model.hidden)
                    .frame(width: geometry.size.width, height: geometry.size.height)
                if layout.usesSidebar {
                    ScrollView {
                        VStack(spacing: 12) {
                            identity
                            notices
                            callControls(compact: true)
                        }
                        .padding(12).frame(maxWidth: .infinity)
                    }
                    .frame(width: layout.sidebarWidth, height: layout.contentHeight)
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                    .padding(CallCompactLayout.margin)
                    .accessibilityIdentifier("call-compact-panel")
                } else {
                    VStack(spacing: 0) {
                        ScrollView {
                            identity.padding(12).frame(maxWidth: .infinity)
                                .background(height(CallHeaderHeight.self))
                        }
                        .frame(height: layout.headerHeight)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                        Spacer(minLength: 0)
                        ScrollView {
                            VStack(spacing: 8) {
                                notices
                                controls
                            }
                            .padding(12).frame(maxWidth: .infinity)
                            .background(height(CallControlsHeight.self))
                        }
                        .frame(height: layout.controlsHeight)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                    }
                    .padding(CallCompactLayout.margin)
                }
            }
            // Sidebar mode emits no height preferences. Retain the last portrait
            // measurements so rotating back never starts with zero-height panels.
            .onPreferenceChange(CallHeaderHeight.self) { if $0 > 0 { headerHeight = $0 } }
            .onPreferenceChange(CallControlsHeight.self) { if $0 > 0 { controlsHeight = $0 } }
        }
    }

    @ViewBuilder private var notices: some View {
        waiting
        if let notice = call.notice {
            Text(notice).font(.footnote).foregroundStyle(.secondary)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func height<Key: PreferenceKey>(_ key: Key.Type) -> some View where Key.Value == CGFloat {
        GeometryReader { geometry in Color.clear.preference(key: key, value: geometry.size.height) }
    }

    private var audioStage: some View {
        ScrollView {
            VStack(spacing: 16) {
                Image(systemName: call.group ? "person.3.fill" : "person.crop.circle.fill")
                    .font(.system(size: 48)).foregroundStyle(Color.pigeon).accessibilityHidden(true)
                identity
                waiting
                if let notice = call.notice { Text(notice).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center) }
                if call.phase.ended { ended }
                else if call.incoming && !call.accepted { incoming }
                else { controls }
                if call.group, !call.phase.ended { participants }
            }
            .padding(.horizontal, 16).padding(.vertical, 12)
            .frame(maxWidth: 620).frame(maxWidth: .infinity)
        }
    }

    private var incoming: some View {
        VStack(spacing: 12) {
            if call.supported {
                Button { Task { await calls.answer(call, camera: false) } } label: {
                    Label(call.offeredVideo ? "Answer with audio" : "Answer", systemImage: "phone.fill")
                        .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, minHeight: 44)
                }.buttonStyle(.borderedProminent).tint(.green).disabled(call.answering)
                if call.offeredVideo && !call.group {
                    Button { Task { await calls.answer(call, camera: true) } } label: {
                        Label("Answer with camera", systemImage: "video.fill")
                            .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }.buttonStyle(.bordered).disabled(call.answering)
                }
                if call.group && call.offeredVideo {
                    Button { Task { await calls.external() } } label: { Text("Answer in Messenger").frame(minHeight: 44) }.disabled(call.answering)
                }
                Text("Your microphone turns on only when you answer. Camera stays off unless you choose it.")
                    .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            } else {
                Button { Task { await calls.external() } } label: { Text("Open Messenger").frame(minHeight: 44) }.buttonStyle(.borderedProminent)
            }
            Button(role: .destructive) { calls.end(call) } label: { Label("Decline", systemImage: "phone.down.fill").frame(minHeight: 44) }.buttonStyle(.bordered)
            if call.answering { ProgressView("Answering…") }
        }
    }

    private var controls: some View { callControls(compact: false) }

    private func callControls(compact: Bool) -> some View {
        VStack(spacing: 12) {
            Group {
                if compact || dynamicTypeSize.isAccessibilitySize {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), alignment: .top),
                                             count: dynamicTypeSize.isAccessibilitySize ? 1 : 2), spacing: 10) {
                        mediaControls
                    }
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .top, spacing: 16) { mediaControls }
                            .fixedSize(horizontal: true, vertical: false)
                        VStack(spacing: 12) { mediaControls }
                    }
                }
            }
            .disabled(!call.canControl)
            if call.camera && !call.group {
                Button { call.video.flip() } label: {
                    Label("Flip camera", systemImage: "arrow.triangle.2.circlepath.camera")
                        .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                        .frame(minHeight: 44)
                }.disabled(!call.canControl)
            }
            Button(role: .destructive) { calls.end(call) } label: {
                Label("End call", systemImage: "phone.down.fill")
                    .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                    .frame(minWidth: compact ? 0 : 140, minHeight: 44)
            }.buttonStyle(.borderedProminent).tint(.red)
        }
    }

    @ViewBuilder private var mediaControls: some View {
        control(call.muted ? "Unmute" : "Mute", call.muted ? "mic.slash.fill" : "mic.fill", on: call.muted) { calls.mute(call) }
        CallRoutePicker(audio: call.audio)
            .fixedSize(horizontal: false, vertical: true)
        if !call.group {
            control("Camera", call.camera ? "video.fill" : "video.slash.fill", on: call.camera) { Task { await calls.camera(call) } }
        }
    }

    private func control(_ label: String, _ icon: String, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 4) {
                Image(systemName: icon).font(.title3).frame(minWidth: 56, minHeight: 56)
                    .background(on ? Color.pigeon.opacity(0.2) : Color(.secondarySystemFill), in: Circle())
                Text(label).font(.caption).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            }
        }
        .buttonStyle(.plain).accessibilityLabel(label).accessibilityValue(on ? "On" : "Off")
    }

    private var ended: some View {
        VStack(spacing: 8) {
            Button { calls.dismiss() } label: { Text("Done").frame(minHeight: 44) }.buttonStyle(.borderedProminent)
            Button { Task { await calls.external() } } label: { Text("Open Messenger").frame(minHeight: 44) }.buttonStyle(.bordered)
            Text("Choose this chat in Messenger to call there.").font(.footnote).foregroundStyle(.secondary)
        }
    }

    private var participants: some View {
        VStack(alignment: .leading, spacing: 8) {
            let layout = dynamicTypeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4)) : AnyLayout(HStackLayout(spacing: 8))
            layout {
                Text("People").font(.headline)
                if !dynamicTypeSize.isAccessibilitySize { Spacer(minLength: 8) }
                Button { adding = true } label: { Label("Ring people", systemImage: "person.badge.plus").frame(minHeight: 44) }
                    .disabled(!call.canInvite)
            }
            Label(call.muted ? "You · Muted" : "You", systemImage: call.muted ? "mic.slash" : "person.fill")
            ForEach(call.participants) { person in
                layout {
                    Text(person.name).fixedSize(horizontal: false, vertical: true)
                    if !dynamicTypeSize.isAccessibilitySize { Spacer(minLength: 8) }
                    if person.ringing { Text("Ringing…").font(.footnote).foregroundStyle(.secondary) }
                    else if person.muted { Image(systemName: "mic.slash.fill").accessibilityLabel("Muted") }
                }
            }
            if call.participants.isEmpty { Text("Waiting for others to join").foregroundStyle(.secondary).font(.footnote) }
        }
        .padding(12).background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 16))
    }
}

@MainActor private struct CallInvite: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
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
                    let layout = dynamicTypeSize.isAccessibilitySize
                        ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4)) : AnyLayout(HStackLayout(spacing: 8))
                    layout {
                        Text("\(selection.chosen.count) selected · \(eligible.count) eligible")
                        if !dynamicTypeSize.isAccessibilitySize { Spacer(minLength: 8) }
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
            .pigeonGroups()
            .searchable(text: $query, prompt: "Search group members")
            .navigationTitle("Ring people")
            .navigationBarTitleDisplayMode(.inline)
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
                ScrollView {
                    VStack(spacing: 12) {
                        Label("Unlock Pigeon to view this call", systemImage: "lock.fill")
                            .fixedSize(horizontal: false, vertical: true)
                        if call.accepted, !call.phase.ended {
                            Button { calls.minimize(call) } label: { Text("Minimize call").frame(minHeight: 44) }
                        }
                        Button(role: .destructive) { calls.end(call); calls.dismiss() } label: { Text("End call").frame(minHeight: 44) }
                    }
                    .multilineTextAlignment(.center).padding(16).frame(maxWidth: 620).frame(maxWidth: .infinity)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(.systemBackground))
            } else { CallScreen(call: call, calls: calls) }
        }
        .interactiveDismissDisabled()
        .privacySensitive()
    }
}

/// Bounds scrollable chrome independently of its text's intrinsic height. Insets
/// describe only the visible panels; the remote picture always fills the stage.
struct CallCompactLayout {
    static let margin: CGFloat = 16
    let usesSidebar: Bool
    let sidebarWidth: CGFloat
    let contentHeight: CGFloat
    let headerHeight: CGFloat
    let controlsHeight: CGFloat

    var reserved: CallStageInsets {
        if usesSidebar { return CallStageInsets(trailing: sidebarWidth + Self.margin) }
        return CallStageInsets(top: headerHeight + Self.margin, bottom: controlsHeight + Self.margin)
    }

    init(size: CGSize, headerHeight: CGFloat, controlsHeight: CGFloat) {
        let width = Self.length(size.width), height = Self.length(size.height)
        usesSidebar = width > height
        sidebarWidth = min(max(0, width - 2 * Self.margin), min(320, max(220, width * 0.36)))
        contentHeight = max(0, height - 2 * Self.margin)
        // Keep a usable preview gap even when accessibility text, a long title or
        // a waiting notice makes both portrait panels need vertical scrolling.
        let chromeBudget = contentHeight - min(120, contentHeight / 3)
        self.headerHeight = min(Self.length(headerHeight), max(chromeBudget * 0.4, chromeBudget - Self.length(controlsHeight)))
        self.controlsHeight = min(Self.length(controlsHeight), chromeBudget - self.headerHeight)
    }

    private static func length(_ value: CGFloat) -> CGFloat { value.isFinite ? max(0, value) : 0 }
}

private struct CallHeaderHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

private struct CallControlsHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}
