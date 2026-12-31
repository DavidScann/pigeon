import Foundation

/// The reply chosen for an attachment, before preparing its file can suspend.
/// The selection identifies one use of a target, including when the same message is chosen again.
struct AttachmentReply: Equatable {
    let thread, id: String
    let name, text: String?
    let selection: UUID
}

extension Outbox.Item {
    /// Keep the quote with the queued item; retries use it independently of the composer.
    func answering(_ target: AttachmentReply?) -> Self {
        guard let target, target.thread == thread else { return self }
        var item = self
        (item.reply, item.replyName, item.replyText) = (target.id, target.name, target.text)
        return item
    }
}
