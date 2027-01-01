import SwiftUI

/// Nothing is sent when the shortcut runs or when the review opens.
struct ShareReview: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    let draft: IncomingShare
    @State private var text: String
    @State private var files: [URL]
    @State private var choosing = false

    init(_ draft: IncomingShare) {
        self.draft = draft
        _text = State(initialValue: draft.text ?? "")
        _files = State(initialValue: draft.files)
    }

    private var valid: Bool { draft.text == nil ? !files.isEmpty : IncomingShare.cleanText(text) != nil }
    private var current: Bool {
        model.given === draft && model.isCurrentAccount(draft.generation) && !model.hidden && !model.expired
    }

    var body: some View {
        Group {
            if !current { Color.clear }
            else if choosing {
                Forward(message: nil, files: files, text: draft.text == nil ? nil : IncomingShare.cleanText(text))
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
                                TextEditor(text: $text).frame(minHeight: 128).accessibilityIdentifier("share-text")
                            } header: { Text("Message") } footer: {
                                if !valid { Text("Enter a message up to 20,000 UTF-8 bytes.").foregroundStyle(.red) }
                            }
                        } else {
                            Section {
                                ForEach(files, id: \.self) { file in
                                    HStack {
                                        Label(file.lastPathComponent, systemImage: "doc").lineLimit(2)
                                        Spacer()
                                        Button(role: .destructive) { files.removeAll { $0 == file } } label: {
                                            Image(systemName: "minus.circle").frame(width: 44, height: 44)
                                        }.buttonStyle(.borderless).accessibilityLabel("Remove " + file.lastPathComponent)
                                    }
                                }
                            } header: { Text(files.count == 1 ? "1 file" : "\(files.count) files") }
                            footer: { Text("Photos and videos may be resized. Other files may include their original metadata, including location. Some chats limit files to 25 MB.") }
                        }
                        Section {
                            Button("Choose chats") { if current && valid { choosing = true } }
                                .disabled(!valid || !model.sendingAllowed || !model.online || model.session == nil && !model.demo)
                                .accessibilityIdentifier("share-choose")
                        } footer: { Text("Tap Send beside each chat on the next screen to share.") }
                    }
                    .navigationTitle("Review share").navigationBarTitleDisplayMode(.inline)
                    .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
                }
            }
        }
        .privacySensitive()
        .onChange(of: current) { if !$0 { dismiss() } }
    }
}
