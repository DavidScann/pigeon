import Foundation
#if canImport(UIKit)
import UIKit
#endif

extension Model {
    /// Locks and account boundaries also retire work that might otherwise finish after unlocking.
    func cancelIncomingLink() {
        incomingLinkTask?.cancel()
        incomingLinkTask = nil
        incomingCompose = false
        invited = nil
    }

    /// A recognized link is consumed even while locked/changing accounts: OpenURL must not
    /// hand its original query to another app. No work is queued for a later account/unlock.
    @discardableResult
    func follow(_ link: IncomingLink) -> Bool {
        guard account != nil, !accountBusy, !hidden, !Task.isCancelled else { return true }
        cancelIncomingLink()

        switch link.destination {
        case .place(let place):
            recipient = nil
            invited = nil
            incomingCompose = false
            path = []
            menu = []
            tab = 0
            switch place {
            case .chats: break
            case .compose: incomingCompose = true
            case .requests: path = [.list(.requests)]
            case .settings: tab = 1; menu = [.settings]
            }
            return true
        case .invite(let hash):
            incomingCompose = false
            recipient = nil
            invited = Invite(id: hash)
            return true
        case .thread, .username, .web: break
        }

        let generation = accountGeneration
        incomingLinkTask = Task { [weak self] in
            guard let self, self.acceptsIncomingLink(generation) else { return }
            var found: Spot?
            switch link.destination {
            case .thread(let number):
                // A number can name a saved group/thread even when it is absent from the first inbox page.
                found = await self.spot(number)
                guard self.acceptsIncomingLink(generation) else { return }
                if found == nil {
                    let answer = try? await self.ask("chat_with", ["person": number])
                    guard self.acceptsIncomingLink(generation) else { return }
                    if let thread = answer?.words("thread") { found = await self.spot(thread) }
                }
            case .username(let name):
                // Only m.me usernames are matched to saved people, as on Android.
                let answer = try? await self.ask("username_chat", ["username": name])
                guard self.acceptsIncomingLink(generation) else { return }
                if let thread = answer?.words("thread") { found = await self.spot(thread) }
            case .web: break
            case .invite, .place: return
            }
            guard self.acceptsIncomingLink(generation) else { return }
            if let found {
                self.incomingCompose = false
                self.recipient = nil
                self.invited = nil
                self.show(found)
            } else {
                // Never forward the input URL, its query, or a custom scheme to the browser.
                _ = await UIApplication.shared.open(link.web)
            }
        }
        return true
    }

    private func acceptsIncomingLink(_ generation: Int) -> Bool {
        isCurrentAccount(generation) && !hidden && !Task.isCancelled
    }
}
