import Foundation

/// A public audio-session port, independent of AVFoundation for policy tests.
struct CallRoutePort: Equatable {
    enum Kind { case microphone, receiver, speaker, headset, bluetooth, car, usb, other }
    let uid: String
    let name: String
    let kind: Kind
}

struct CallRouteChoice: Identifiable, Equatable {
    static let receiverID = "receiver"
    static let speakerID = "speaker"
    static let systemID = "system"
    let id: String
    let name: String
    let kind: CallRoutePort.Kind
    let inputUID: String?
    let canSelect: Bool

    var symbol: String {
        switch kind {
        case .receiver: return "iphone"
        case .speaker: return "speaker.wave.3.fill"
        case .headset: return "headphones"
        case .bluetooth: return "earbuds"
        case .car: return "car.fill"
        case .usb: return "cable.connector"
        case .microphone, .other: return "hifispeaker.fill"
        }
    }
}

/// Available inputs are the public iOS inventory of connected call devices.
/// Outputs describe only the route in use; they are never a discovery list.
struct CallRouteSnapshot: Equatable {
    var availableInputs: [CallRoutePort]
    var inputs: [CallRoutePort]
    var outputs: [CallRoutePort]
    var hasReceiver: Bool

    var microphone: CallRoutePort? { availableInputs.first { $0.kind == .microphone } }

    var current: CallRouteChoice? {
        guard let output = outputs.first else { return nil }
        switch output.kind {
        case .receiver:
            return CallRouteChoice(id: CallRouteChoice.receiverID, name: "iPhone", kind: .receiver,
                                   inputUID: microphone?.uid, canSelect: microphone != nil)
        case .speaker:
            return CallRouteChoice(id: CallRouteChoice.speakerID, name: "Speaker", kind: .speaker,
                                   inputUID: microphone?.uid, canSelect: microphone != nil)
        default:
            // The preferred input is a request. Only the actual input/output
            // pair can identify which named headset is carrying this call.
            if let input = inputs.first(where: { $0.kind == output.kind && $0.kind != .microphone }),
               availableInputs.contains(where: { $0.uid == input.uid }) {
                return choice(input: input, name: output.name)
            }
            return CallRouteChoice(id: "output:" + output.uid, name: title(output), kind: output.kind,
                                   inputUID: nil, canSelect: false)
        }
    }

    var choices: [CallRouteChoice] {
        var result: [CallRouteChoice] = []
        for input in availableInputs where input.kind != .microphone && input.kind != .receiver && input.kind != .speaker {
            let item = choice(input: input)
            if !result.contains(where: { $0.id == item.id }) { result.append(item) }
        }
        if let current, current.kind != .receiver, current.kind != .speaker,
           !result.contains(where: { $0.id == current.id }) { result.append(current) }
        result.sort {
            let left = rank($0.kind), right = rank($1.kind)
            if left != right { return left < right }
            let order = $0.name.localizedCaseInsensitiveCompare($1.name)
            return order == .orderedSame ? $0.id < $1.id : order == .orderedAscending
        }
        // iOS cannot force the receiver past an attached wired output. Do not
        // promise that selecting the built-in microphone would bypass it.
        let wired = (availableInputs + outputs).contains { $0.kind == .headset }
        if hasReceiver {
            result.append(CallRouteChoice(id: CallRouteChoice.receiverID, name: "iPhone", kind: .receiver,
                                          inputUID: microphone?.uid, canSelect: microphone != nil && !wired))
        }
        result.append(CallRouteChoice(id: CallRouteChoice.speakerID, name: "Speaker", kind: .speaker,
                                      inputUID: microphone?.uid, canSelect: microphone != nil))
        return result
    }

    private func choice(input: CallRoutePort, name: String? = nil) -> CallRouteChoice {
        CallRouteChoice(id: "input:" + input.uid, name: title(input, name: name), kind: input.kind,
                        inputUID: input.uid, canSelect: true)
    }

    private func title(_ port: CallRoutePort, name: String? = nil) -> String {
        let text = (name ?? port.name).trimmingCharacters(in: .whitespacesAndNewlines)
        if !text.isEmpty { return text }
        switch port.kind {
        case .bluetooth: return "Bluetooth headset"
        case .headset: return "Headphones"
        case .usb: return "USB audio"
        case .car: return "Car audio"
        default: return "Audio device"
        }
    }

    private func rank(_ kind: CallRoutePort.Kind) -> Int {
        switch kind {
        case .bluetooth: return 0
        case .headset: return 1
        case .usb: return 2
        case .car: return 3
        default: return 4
        }
    }
}

struct CallRouteState: Equatable {
    var choices: [CallRouteChoice] = []
    var current: CallRouteChoice?
    var isActive = false
    var isInterrupted = false
    var bluetoothAvailable: Bool { choices.contains { $0.kind == .bluetooth && $0.inputUID != nil && $0.canSelect } }
    var protectsNearEar: Bool { isActive && !isInterrupted && current?.kind == .receiver }
}
