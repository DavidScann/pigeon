import Foundation

@MainActor enum StickerSendBridge {
    /// Capture synchronously at the tap, before the preparation Task can start in a different account.
    static func driver(model: Model, outbox: Outbox, thread: String) -> StickerSend.Driver? {
        guard let account = model.account, let session = model.session, model.outbox === outbox else { return nil }
        let generation = model.accountGeneration, context = outbox.forwarding.context
        let current = { model.account == account && model.session == session && model.isCurrentAccount(generation)
            && model.outbox === outbox && outbox.forwarding.context == context
            && model.sendingAllowed && !model.hidden && !Task.isCancelled }
        guard current() else { return nil }
        return StickerSend.Driver(current: current, route: {
            guard current() else { throw CancellationError() }
            let info = await model.info(thread)
            guard current() else { throw CancellationError() }
            guard let info else { throw StickerSend.Trouble(words: "Couldn’t check this chat. Try again.") }
            return info.sendKind
        }, place: { ending in current() ? outbox.place(ending) : nil }, fetch: { source, moving, to in
            guard current() else { throw CancellationError() }
            switch source {
            case .catalog(let sticker):
                _ = try await model.ask("sticker_picture", ["sticker": sticker, "moving": moving, "to": to.path], slow: true)
            case .recent(let source, let message):
                _ = try await model.ask("sticker_file", ["message": message, "to": to.path], in: source, slow: true)
            }
            guard current() else { throw CancellationError() }
        }, picture: StickerSendImageIO.picture, convert: StickerSendImageIO.convert)
    }
}
