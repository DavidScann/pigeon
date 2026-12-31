import Foundation

/// Read marks follow the newest received row's visible end, as Android's markVisibleHead does.
struct ReadVisibility {
    struct Scope: Equatable {
        let account, inbox: String
        let generation: Int

        init?(account: String?, inbox: String, generation: Int) {
            guard let account, !account.isEmpty, !inbox.isEmpty else { return nil }
            self.account = account
            self.inbox = inbox
            self.generation = generation
        }
    }

    /// Events do not carry a read mark. Recent event/reaction changes can need another look.
    struct Head: Hashable {
        let id: String
        var news: [String] = []
    }

    enum Target: Hashable { case end, head(Head) }

    struct Layout: Equatable {
        var generation: Int?
        var viewport: CGSize = .zero
        var frames: [Target: CGRect] = [:]

        var atEnd: Bool { shows(.end) }
        func shows(_ target: Target) -> Bool {
            ReadVisibility.visibleEnd(frames[target], viewport: viewport)
        }

        mutating func merge(_ other: Layout) {
            if let generation = other.generation { self.generation = generation }
            if other.viewport != .zero { viewport = other.viewport }
            frames.merge(other.frames) { _, new in new }
        }
    }

    struct Context: Equatable {
        var presented = false
        var foreground = false
        var unlocked = false
        var shown = false
        var covered = false
        var preview = false
        var jumping = false

        var allowed: Bool { presented && foreground && unlocked && shown && !covered && !preview && !jumping }
    }

    private(set) var owner: Scope?
    var context = Context()
    var layoutGeneration = 0
    var layout = Layout()

    /// A view keeps its original account, including across a switch away and back.
    mutating func bind(_ scope: Scope?) -> Bool {
        guard let scope else { return false }
        if owner == nil { owner = scope }
        return owner == scope
    }

    func allows(_ head: Head, current: Scope?) -> Bool {
        owner != nil && owner == current && context.allowed && layout.generation == layoutGeneration && layout.shows(.head(head))
    }

    static func head(_ rows: [Message]) -> Head? {
        guard let index = rows.firstIndex(where: { !$0.event }), !rows[index].id.isEmpty else { return nil }
        let news = rows.prefix(index + 50).map { $0.event ? "event:" + $0.id : $0.reactions ?? "" }
        return Head(id: rows[index].id, news: news)
    }

    /// Coordinates are measured before ChatView's vertical flip: minY is the row's reading end.
    /// A long row may extend above the viewport; its newest end must still be on screen.
    static func visibleEnd(_ frame: CGRect?, viewport: CGSize) -> Bool {
        guard let frame, viewport.width.isFinite, viewport.height.isFinite, viewport.width > 0, viewport.height > 0,
              frame.origin.x.isFinite, frame.origin.y.isFinite, frame.width.isFinite, frame.height.isFinite,
              frame.width > 0, frame.height > 0 else { return false }
        return frame.maxX > 0 && frame.minX < viewport.width && frame.minY >= 0 && frame.minY < viewport.height
    }
}
