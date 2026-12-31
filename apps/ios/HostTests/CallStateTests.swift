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
        print("Call state: expiry, malformed rings, lifecycle and terminal events passed")
    }
}
