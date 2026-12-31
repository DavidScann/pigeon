import Foundation

@main struct CallBridgeTests {
    static func main() async throws {
        do {
            _ = try await CallBridge.ask(["op":"open","inbox":"/synthetic/inbox","account":"1","peer":"2","key":"00","cookies":"synthetic","calls":false])
            fatalError("No native open is allowed without consent")
        } catch let error as CallBridgeError { precondition(error.code == "consent_required") }
        do {
            _ = try await CallBridge.ask(["op":"people","handle":UInt64.max])
            fatalError("A stale handle cannot read a call")
        } catch let error as CallBridgeError { precondition(error.code == "no_call") }
        let left = try await CallBridge.ask(["op":"leave","handle":UInt64.max])
        precondition(left["ok"] as? Bool == true)
        var pcm = [Int16](repeating:123,count:960)
        let count = pcm.count
        pcm.withUnsafeMutableBufferPointer { pigeon_call_play(UInt64.max,$0.baseAddress!,count) }
        precondition(pcm.allSatisfy { $0 == 0 })
        pcm = [Int16](repeating:123,count:960)
        pcm.withUnsafeMutableBufferPointer { pigeon_call_said(UInt64.max,$0.baseAddress!,count) }
        precondition(pcm.allSatisfy { $0 == 0 })
        var picture = [UInt8](repeating:99,count:1024)
        let size = picture.withUnsafeMutableBufferPointer { pigeon_call_seen(UInt64.max,$0.baseAddress!,1024,0) }
        precondition(size == 0 && picture.allSatisfy { $0 == 99 })
        precondition(pigeon_call_rate(UInt64.max) == 0 && !pigeon_call_wants_refresh(UInt64.max))
        pigeon_call_refresh(UInt64.max)
        CallBridge.end(UInt64.max)
        print("Call C/Swift bridge: JSON ownership, consent, stale handles, silent PCM and video defaults passed")
    }
}
