import SwiftUI

/// The same background, bubbles and text as the chat, before changing either shared or device settings.
struct ThemePreviewSheet: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var looks: Looks
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    let theme: ThemeData
    let title: String
    let everyone, deviceOverride: Bool
    let apply: (Bool) async -> Bool
    @State private var dark: Bool?
    @State private var applying = false
    @State private var failure = false
    @State private var downloading = false
    @State private var message = ""

    private var shown: ThemeData { looks.theme(theme.id) ?? theme }
    private var look: Look { Look(shown, dark: dark ?? (scheme == .dark)) }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    sample
                        .listRowInsets(EdgeInsets()).listRowBackground(Color.clear).listRowSeparator(.hidden)
                }
                Section {
                    Toggle("Dark preview", isOn: Binding { dark ?? (scheme == .dark) } set: { dark = $0 })
                        .accessibilityIdentifier("theme.preview.dark")
                } footer: {
                    Text("Preview only. Your chat follows your app’s appearance.")
                }
                if let issue = looks.pictureIssues[look.picture], looks.pictures[look.picture] == nil {
                    Section {
                        Text(issue).font(.footnote).foregroundStyle(.secondary)
                        Button {
                            downloading = true
                            Task {
                                await looks.want(look.picture, theme: theme.id, automatic: false)
                                downloading = false
                            }
                        } label: {
                            HStack {
                                if downloading { ProgressView() }
                                Label("Load background", systemImage: "arrow.down.circle")
                            }
                        }
                        .disabled(downloading || !model.online).accessibilityIdentifier("theme.background.load")
                    }
                }
                Section {
                    Button { choose(shared: false) } label: {
                        Text("Use on this device").fixedSize(horizontal: false, vertical: true)
                    }
                    .disabled(applying)
                    .accessibilityIdentifier("theme.apply.device")
                } footer: {
                    Text("Replaces this chat’s color and background photo on this device.")
                }
                if everyone {
                    Section {
                        Button { choose(shared: true) } label: {
                            Text("Use for everyone in this chat").fixedSize(horizontal: false, vertical: true)
                        }
                        .disabled(applying || !model.online || !model.sendingAllowed)
                        .accessibilityIdentifier("theme.apply.everyone")
                    } footer: {
                        if !model.sendingAllowed {
                            Text("Turn on Allow sending in Settings to change the theme for everyone.").font(.footnote).foregroundStyle(.secondary)
                        } else if !model.online {
                            Text("Connect to change the theme for everyone.").font(.footnote).foregroundStyle(.secondary)
                        }
                        if deviceOverride {
                            Text("Your device has its own appearance. Reset it in Theme to see a shared theme here.")
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                }
                if applying || failure {
                    Section {
                        if applying { ProgressView("Changing theme…").frame(maxWidth: .infinity) }
                        if failure { Text("The theme couldn’t be changed. Try again.").font(.footnote).foregroundStyle(.secondary) }
                    }
                }
            }
            .pigeonGroups()
            .navigationTitle(shown.label).navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(applying) } }
            .interactiveDismissDisabled(applying)
            .accessibilityIdentifier("theme.preview")
        }
    }

    private var sample: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "chevron.left").foregroundStyle(look.keyColor)
                Image(systemName: "person.crop.circle.fill").font(.title2).foregroundStyle(look.keyColor)
                Text(title).font(.headline).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    .foregroundStyle(look.barInk.map { Color(argb: $0) } ?? .primary)
                Spacer()
                Image(systemName: "phone.fill").foregroundStyle(look.keyColor)
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .background(look.bar.map { Color(argb: $0) } ?? Color(.secondarySystemBackground))
            VStack(alignment: .leading, spacing: 10) {
                Text("Today, 9:41 AM").font(.caption).foregroundStyle(look.groundInk).frame(maxWidth: .infinity)
                bubble("How does this look?", own: false)
                bubble("A little more like us.", own: true)
                bubble("See you soon!", own: false)
                Text("Seen").font(.caption2).foregroundStyle(look.groundInk).frame(maxWidth: .infinity, alignment: .trailing)
            }
            .padding(12).frame(maxWidth: .infinity)
            .background { Backdrop(look: look, preview: true) }
            HStack {
                Image(systemName: "plus.circle.fill").foregroundStyle(look.footKeyColor)
                HStack(spacing: 6) {
                    TextField("Message", text: $message, prompt: Text("Message").foregroundColor(look.fieldHintColor))
                        .foregroundStyle(look.fieldInkColor).tint(look.fieldKeyColor)
                        .accessibilityLabel("Preview message").accessibilityIdentifier("theme.preview.message")
                    Image(systemName: "face.smiling").foregroundStyle(look.fieldKeyColor)
                }
                .padding(.horizontal, 10).padding(.vertical, 8).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .background(look.field.map { Color(argb: $0) } ?? Color(.secondarySystemFill), in: Capsule())
                .environment(\.colorScheme, look.fieldScheme ?? ((dark ?? (scheme == .dark)) ? .dark : .light))
                Text("👍")
            }
            .padding(.horizontal, 12).padding(.vertical, 8).background {
                if let foot = look.foot { Color(argb: foot) }
                else { Rectangle().fill(.regularMaterial) }
            }
        }
        .background(Color(.systemBackground)).clipShape(RoundedRectangle(cornerRadius: 16))
        .overlay { RoundedRectangle(cornerRadius: 16).strokeBorder(Color(.separator).opacity(0.4)) }
        .environment(\.colorScheme, (dark ?? (scheme == .dark)) ? .dark : .light)
    }

    private func bubble(_ words: String, own: Bool) -> some View {
        let fill = own ? look.own : look.other
        return Text(words).fixedSize(horizontal: false, vertical: true).padding(.horizontal, 12).padding(.vertical, 8)
            .foregroundStyle(own ? look.ownInk : look.otherInk)
            .background {
                if let fill { LinearGradient(colors: fill.colors.map { Color(argb: $0) }, startPoint: .top, endPoint: .bottom) }
                else { Color.incoming }
            }
            .clipShape(RoundedRectangle(cornerRadius: 18))
            .frame(maxWidth: .infinity, alignment: own ? .trailing : .leading)
    }

    private func choose(shared: Bool) {
        guard !applying else { return }
        applying = true
        failure = false
        Task {
            let done = await apply(shared)
            applying = false
            failure = !done
        }
    }
}
