import SwiftUI

/// Nothing is sent when the shortcut runs or when the review opens.
struct ShareReview: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var typeSize
    @ScaledMetric(relativeTo: .body) private var editorHeight: CGFloat = 84
    let draft: IncomingShare
    @State private var text: String
    @State private var files: [URL]
    @State private var caption: String
    @State private var asFiles = false
    @State private var choosing = false

    init(_ draft: IncomingShare) {
        self.draft = draft
        _text = State(initialValue: draft.text ?? "")
        _caption = State(initialValue: draft.caption)
        _files = State(initialValue: draft.files)
    }

    private var picture: Bool {
        guard files.count == 1, let file = files.first else { return false }
        let mime = FileType.mime(file)
        return mime.hasPrefix("image/") || mime.hasPrefix("video/")
    }
    private var valid: Bool {
        if draft.text != nil { return IncomingShare.cleanText(text) != nil }
        guard !files.isEmpty else { return false }
        return caption.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ||
            picture && !asFiles && IncomingShare.cleanText(caption) != nil
    }
    private var current: Bool {
        model.given === draft && model.isCurrentAccount(draft.generation) && !model.hidden && !model.expired
    }

    var body: some View {
        Group {
            if !current { Color.clear }
            else if choosing {
                Forward(message: nil, files: files, text: draft.text == nil ? nil : IncomingShare.cleanText(text),
                        asFiles: asFiles, caption: IncomingShare.cleanText(caption) ?? "")
            } else {
                NavigationStack {
                    Form {
                        Section {
                            LabeledContent("From", value: model.name.isEmpty ? "Current account" : model.name)
                            if !model.sendingAllowed { Text("Turn on Allow sending in Settings to share.").foregroundStyle(.secondary) }
                            else if !model.online { Text("Waiting for a connection…").foregroundStyle(.secondary) }
                        }
                        if draft.text != nil {
                            Section {
                                TextEditor(text: $text).frame(minHeight: editorHeight)
                                    .accessibilityLabel("Message").accessibilityIdentifier("share-text")
                            } header: { Text("Message") } footer: {
                                if !valid { Text("Enter a message up to 20,000 UTF-8 bytes.").foregroundStyle(.red) }
                            }
                        } else {
                            Section {
                                ForEach(files, id: \.self) { file in
                                    HStack {
                                        Label(file.lastPathComponent, systemImage: "doc")
                                            .lineLimit(typeSize.isAccessibilitySize ? nil : 2).truncationMode(.middle)
                                        Spacer()
                                        Button(role: .destructive) { files.removeAll { $0 == file } } label: {
                                            Image(systemName: "minus.circle").frame(width: 44, height: 44)
                                        }.buttonStyle(.borderless).accessibilityLabel("Remove " + file.lastPathComponent)
                                    }
                                    .pigeonPhotoRow(vertical: 3)
                                }
                            } header: { Text(files.count == 1 ? "1 file" : "\(files.count) files") }
                            footer: { Text("Files can include their original metadata, including location. Some chats limit files to 25 MB.") }
                            if !files.isEmpty {
                                Section {
                                    Toggle("Send as file", isOn: $asFiles)
                                    if picture && !asFiles || !caption.isEmpty {
                                        TextField("Add a caption", text: $caption, axis: .vertical).lineLimit(1...4)
                                    }
                                } footer: {
                                    if !valid { Text("Use a caption up to 20,000 UTF-8 bytes with a single photo or video, or clear the caption.").foregroundStyle(.red) }
                                    else if asFiles { Text(FilePrivacy.disclosure) }
                                    else { Text("Photos and videos may be resized. In encrypted chats, compatible audio becomes a playable voice message.") }
                                }
                            }
                        }
                        Section {
                            Button("Choose chats") { if current && valid { choosing = true } }
                                .disabled(!valid || !model.sendingAllowed || !model.online || model.session == nil && !model.demo)
                                .accessibilityIdentifier("share-choose")
                        } footer: { Text("Tap Send beside each chat on the next screen to share.") }
                    }
                    .pigeonGroups().scrollDismissesKeyboard(.interactively)
                    .navigationTitle("Review share").navigationBarTitleDisplayMode(.inline)
                    .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
                }
            }
        }
        .privacySensitive()
        .onChange(of: current) { if !$0 { dismiss() } }
    }
}
