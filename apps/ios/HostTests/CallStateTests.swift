import Foundation

@main struct CallStateTests {
    static func main() {
        let now = Date(timeIntervalSince1970: 1_000)
        let status: [String: Any] = ["e2ee": ["call_token":"ab", "call_thread":"42", "video_call":true, "call_until_ms":1_060_000.0]]
        let ring = CallRing(status, now: now)!
        precondition(ring.token == "ab" && ring.thread == "42" && ring.video)
        precondition(CallRing(status, now: now.addingTimeInterval(60)) == nil)
        for token in ["", "-1", "AB", "../private", String(repeating:"a", count:17)] {
            precondition(CallRing(["call_token":token,"call_until_ms":1_060_000.0], now: now) == nil)
        }
        precondition(CallRing(["call_token":"ab","call_until_ms":Double.infinity], now:now) == nil)
        precondition(CallRing(["call_token":"ab","call_until_ms":Double.nan], now:now) == nil)
        var phase = CallPhase.preparing
        for (event, expected) in [(1,CallPhase.ringing),(4,.connecting),(5,.talking),(6,.reconnecting),(5,.talking)] {
            phase = phase.receiving(event, incoming:false)
            precondition(phase == expected)
        }
        precondition(CallPhase.incoming.receiving(2, incoming:true) == .incoming)
        for event in [3,10,11,12,13,14,15] {
            let ended = phase.receiving(event, incoming:false)
            precondition(ended.ended)
            for late in 0...15 { precondition(ended.receiving(late, incoming:false) == ended) }
        }
        let account = CallOrigin(account:"1", inbox:"/one/inbox", session:1)
        precondition(account != CallOrigin(account:"2", inbox:"/two/inbox", session:2))
        precondition(account != CallOrigin(account:"1", inbox:"/one/inbox", session:3))
        precondition(ring.key(in: account) != ring.key(in: CallOrigin(account: "1", inbox: "/other/inbox", session: 1)))
        let waiting = CallWaitingOffer(origin: account, ring: ring)
        precondition(waiting.isCurrent(in: account, at: now))
        precondition(!waiting.isCurrent(in: nil, at: now))
        precondition(!waiting.isCurrent(in: account, at: ring.until))
        precondition(!waiting.isCurrent(in: CallOrigin(account: "1", inbox: "/one/inbox", session: 2), at: now))
        for event in [4, 5, 6] { precondition(CallPhase.incoming.receiving(event, incoming: true) == .incoming) }
        precondition(CallPhase.talking.receiving(4, incoming: false) == .talking)
        precondition(CallPhase.reconnecting.receiving(4, incoming: false) == .reconnecting)
        invitations()
        print("Call state: expiry, malformed rings, terminal events, quiet waiting, search and bounded invitation selection passed")
    }

    private static func invitations() {
        let fifty = (2...51).map(String.init), fiftyOne = (2...52).map(String.init)
        precondition(CallInvitePolicy.recipients([], eligible: fifty) == nil)
        precondition(CallInvitePolicy.recipients(["2", "2", "3"], eligible: fifty) == ["2", "3"])
        precondition(CallInvitePolicy.recipients(["1", "2"], eligible: fifty) == nil)
        precondition(CallInvitePolicy.recipients(fifty, eligible: fifty)?.count == 50)
        precondition(CallInvitePolicy.recipients(fiftyOne, eligible: fiftyOne) == nil)
        for id in ["", "-1", " 2", "2.0", "１２", String(repeating: "1", count: 21)] {
            precondition(!CallInvitePolicy.identifier(id))
            precondition(CallInvitePolicy.recipients([id], eligible: [id]) == nil)
        }
        precondition(CallInvitePolicy.matches("   ", name: "Synthetic member"))
        precondition(CallInvitePolicy.matches(" sYntH ", name: "Synthetic member"))
        precondition(CallInvitePolicy.matches("bird", name: "Synthetic member", nickname: "Bird friend"))
        precondition(!CallInvitePolicy.matches("missing", name: "Synthetic member"))
        var selection = CallInviteSelection()
        selection.toggle("2", eligible: fifty)
        precondition(selection.chosen == ["2"])
        precondition(!selection.selectAll(eligible: fiftyOne) && selection.chosen == ["2"])
        precondition(selection.selectAll(eligible: fifty) && selection.chosen.count == 50)
        selection.toggle("52", eligible: fiftyOne)
        precondition(selection.chosen.count == 50 && !selection.chosen.contains("52"))
        selection.toggle("2", eligible: fiftyOne)
        selection.toggle("52", eligible: fiftyOne)
        precondition(selection.chosen.count == 50 && selection.chosen.contains("52") && !selection.chosen.contains("2"))
        selection.reconcile(eligible: ["3"])
        precondition(selection.chosen == ["3"])
        selection.toggle("999", eligible: ["3"])
        precondition(selection.chosen == ["3"])
        selection.clear()
        precondition(selection.chosen.isEmpty && !selection.selectAll(eligible: []))
    }
}
