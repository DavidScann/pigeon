/// Latest chat permissions for immediate admission. Dispatch always asks the inbox again.
/// Keep queued chats pinned even if the user browses many other conversations offline.
struct ActionRoutes {
    private var stamps: [String: PendingAction.RouteStamp] = [:]
    private var recent: [String] = []
    private var revision = 0

    static func route(_ info: Info) -> PendingAction.Route {
        guard info.known, !info.held, !info.blocked else { return .unavailable }
        switch (info.sendKind, info.encrypted) {
        case (1, false): return .plain
        case (2, true): return .encrypted
        default: return .unavailable
        }
    }

    subscript(thread: String) -> PendingAction.RouteStamp? { stamps[thread] }

    mutating func remember(_ info: Info, in thread: String, pending: [PendingAction]) {
        guard !thread.isEmpty else { return }
        let route = Self.route(info)
        if stamps[thread]?.route != route {
            revision += 1
            stamps[thread] = .init(route: route, revision: revision)
        }
        recent.removeAll { $0 == thread }
        recent.append(thread)
        if recent.count > 128 {
            let pinned = Set(pending.map(\.thread))
            if let index = recent.firstIndex(where: { !pinned.contains($0) }) {
                stamps[recent.remove(at: index)] = nil
            }
        }
    }
}
