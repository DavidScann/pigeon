import Foundation

@main struct CallRouteTests {
    static var checks = 0
    static let mic = CallRoutePort(uid: "mic", name: "iPhone Microphone", kind: .microphone)
    static let receiver = CallRoutePort(uid: "ear", name: "Receiver", kind: .receiver)
    static let speaker = CallRoutePort(uid: "loud", name: "Speaker", kind: .speaker)
    static let buds = CallRoutePort(uid: "buds", name: "Alice’s AirPods", kind: .bluetooth)
    static let car = CallRoutePort(uid: "car", name: "My car", kind: .car)
    static let wired = CallRoutePort(uid: "wire", name: "Wired headset", kind: .headset)
    static let usb = CallRoutePort(uid: "usb", name: "USB conference headset", kind: .usb)

    static func expect(_ condition: @autoclosure () -> Bool, _ message: String, line: Int = #line) {
        checks += 1
        precondition(condition(), "Line \(line): \(message)")
    }

    static func main() {
        var snapshot = CallRouteSnapshot(availableInputs: [mic], inputs: [mic], outputs: [receiver], hasReceiver: true)
        expect(snapshot.choices.map(\.id) == ["receiver", "speaker"], "a handset offers receiver and speaker")
        expect(snapshot.current?.id == "receiver" && snapshot.current?.name == "iPhone", "actual receiver is named")
        var state = CallRouteState(choices: snapshot.choices, current: snapshot.current, isActive: true)
        expect(state.protectsNearEar, "active handset audio requires near-ear protection")
        expect(!state.bluetoothAvailable, "no Bluetooth device is invented")
        state.isInterrupted = true
        expect(!state.protectsNearEar, "interrupted audio releases our proximity lease")
        state.isInterrupted = false; state.isActive = false
        expect(!state.protectsNearEar, "stopped audio does not retain proximity")
        state.isActive = true
        snapshot.outputs = [speaker]
        state.current = snapshot.current
        expect(state.current?.id == "speaker" && !state.protectsNearEar, "speaker is actual and never uses near-ear monitoring")

        snapshot.availableInputs = [mic, buds, wired, usb, car]
        snapshot.inputs = [buds]; snapshot.outputs = [buds]
        expect(snapshot.choices.map(\.id) == ["input:buds", "input:wire", "input:usb", "input:car", "receiver", "speaker"], "named connected communication devices precede the built-ins")
        expect(snapshot.current?.id == "input:buds" && snapshot.current?.name == buds.name, "the actual Bluetooth input/output pair is checked")
        state = CallRouteState(choices: snapshot.choices, current: snapshot.current, isActive: true)
        expect(state.bluetoothAvailable && !state.protectsNearEar, "connected HFP is available and bypasses proximity")
        expect(snapshot.choices.first { $0.id == "receiver" }?.canSelect == false, "a wired output cannot be bypassed with a receiver promise")
        expect(snapshot.choices.first { $0.id == "speaker" }?.canSelect == true, "speaker remains explicitly selectable with headsets")

        let sameName = CallRoutePort(uid: "buds-2", name: buds.name, kind: .bluetooth)
        snapshot.availableInputs = [buds, sameName, mic, buds]
        expect(snapshot.choices.filter { $0.kind == .bluetooth }.count == 2, "duplicate port IDs collapse but identical device names remain separately selectable")
        snapshot.inputs = [sameName]; snapshot.outputs = [CallRoutePort(uid: "buds-2-out", name: "Second AirPods output", kind: .bluetooth)]
        expect(snapshot.current?.id == "input:buds-2" && snapshot.current?.name == "Second AirPods output", "the actual output label wins over the input label")

        let outputOnly = CallRoutePort(uid: "phones-out", name: "3.5 mm headphones", kind: .headset)
        snapshot.availableInputs = [mic]; snapshot.inputs = [mic]; snapshot.outputs = [outputOnly]
        expect(snapshot.current?.id == "output:phones-out" && snapshot.current?.name == outputOnly.name, "output-only headphones are still the actual current route")
        expect(snapshot.current?.canSelect == false && snapshot.current?.inputUID == nil, "an output without a public selectable input is not advertised as selectable")
        expect(snapshot.choices.first?.id == "output:phones-out", "output-only current routes are visible in the picker")
        expect(snapshot.choices.first { $0.id == "receiver" }?.canSelect == false, "the receiver is disabled while output-only wired headphones are in use")

        snapshot.outputs = [CallRoutePort(uid: "a2dp", name: "Music speaker", kind: .bluetooth)]
        state = CallRouteState(choices: snapshot.choices, current: snapshot.current, isActive: true)
        expect(state.current?.kind == .bluetooth && !state.bluetoothAvailable, "an active Bluetooth output is not evidence of an available HFP input")
        expect(!state.protectsNearEar, "output-only external audio does not enable handset protection")
        snapshot.availableInputs = [mic, buds]
        expect(snapshot.current?.id == "output:a2dp", "an available but unused Bluetooth input never gets the current-route checkmark")

        snapshot.outputs = [receiver]; snapshot.inputs = [mic]; snapshot.availableInputs = [mic, buds]
        state = CallRouteState(choices: snapshot.choices, current: snapshot.current, isActive: true)
        expect(state.current?.id == "receiver" && state.bluetoothAvailable, "headset availability and the actual handset route are independent")
        expect(state.protectsNearEar, "connected but unused Bluetooth does not disable near-ear handset protection")
        snapshot.hasReceiver = false; snapshot.outputs = [speaker]
        expect(!snapshot.choices.contains { $0.kind == .receiver }, "iPad does not offer an imaginary receiver")
        snapshot.outputs = []; snapshot.availableInputs = []; snapshot.inputs = []
        expect(snapshot.current == nil && snapshot.choices.allSatisfy { !$0.canSelect }, "an unsettled empty route has no false current or selectable device")
        snapshot.availableInputs = [CallRoutePort(uid: "empty-name", name: " \n", kind: .bluetooth)]
        expect(snapshot.choices.first?.name == "Bluetooth headset", "unnamed call devices get a readable fallback")
        print("Call routes: \(checks) synthetic policy checks passed")
    }
}
