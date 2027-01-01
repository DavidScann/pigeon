import Foundation

extension ForwardFlow {
    /// Freeze the owning account and session. A chat's displayed encryption is checked again before every send.
    func configure(model: Model, outbox: Outbox, message: Message?, files: [URL], text: String?,
                   asFiles: Bool = false, caption: String = "") {
        guard driver == nil, let account = model.account, let session = model.session else { return }
        guard files.isEmpty || message == nil && text == nil,
              caption.isEmpty || (files.count == 1 && !asFiles && IncomingShare.cleanText(caption) == caption) else { return }
        if let message, message.unsent || message.event || message.kind.once || message.kind == .viewOnce { return }
        let generation = model.accountGeneration, context = outbox.forwarding.context
        let current = { model.account == account && model.session == session && model.isCurrentAccount(generation)
            && model.sendingAllowed && !model.hidden && outbox.forwarding.context == context && !Task.isCancelled }
        let words = text ?? message.flatMap { $0.kind.filed ? nil : $0.body.isEmpty ? $0.card?.url : $0.body }
        guard words?.isEmpty == false || message?.kind.filed == true || !files.isEmpty else { return }
        driver = Driver(original: message != nil, text: words, current: current, route: { thread in
            guard current(), let info = await model.info(thread), current() else { throw Trouble(words: "Couldn’t check this chat.") }
            return info.sendKind
        }, count: {
            guard current() else { throw Trouble(words: "Connection changed.") }
            guard let message else { return files.count }
            let facts = try await model.ask("parts", ["message": message.id], in: message.thread)
            return facts.flag("encrypted") ? 1 : facts.rows("parts").count
        }, prepare: { index, encrypted in
            guard current() else { throw Trouble(words: "Connection changed.") }
            return try await ForwardMedia.prepare(index, encrypted: encrypted, message: message, files: files,
                                                  asFiles: asFiles, caption: caption, model: model, outbox: outbox, current: current)
        }, send: { thread, payload in
            await outbox.forwarding.send(in: thread, current: current) {
                guard current() else { throw Engine.Refused(code: "no_account") }
                let original: [String: Any?] = ["source": message?.thread, "message": message?.id]
                switch payload {
                case .named: return try await model.ask("forward", original, in: thread)
                case let .text(text, forwarded, encrypted):
                    var fields = forwarded ? original : [:]
                    fields["text"] = text
                    fields["encrypted"] = encrypted
                    return try await model.ask("forward_text", fields, in: thread)
                case let .file(file, forwarded, encrypted):
                    var fields = forwarded ? original : [:]
                    var attachment: [String: Any] = ["path": file.path, "name": file.name, "mime": file.mime, "caption": file.caption,
                        "width": file.width, "height": file.height, "shape": file.shape, "voice": file.voice,
                        "gif": file.gif, "sticker": file.sticker, "once": false]
                    if let thumbnail = file.thumbnail { attachment["thumbnail"] = thumbnail }
                    fields["file"] = attachment
                    fields["encrypted"] = encrypted
                    return try await model.ask("forward_file", fields, in: thread, slow: true)
                }
            }
        })
    }
}
