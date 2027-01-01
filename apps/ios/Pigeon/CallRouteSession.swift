#if os(iOS)
import AVFoundation
import UIKit

extension CallRouteSnapshot {
    @MainActor init(session: AVAudioSession) {
        availableInputs = (session.availableInputs ?? []).map(CallRoutePort.init)
        inputs = session.currentRoute.inputs.map(CallRoutePort.init)
        outputs = session.currentRoute.outputs.map(CallRoutePort.init)
        hasReceiver = UIDevice.current.userInterfaceIdiom == .phone
    }
}

private extension CallRoutePort {
    init(_ port: AVAudioSessionPortDescription) {
        uid = port.uid
        name = port.portName
        switch port.portType {
        case .builtInMic: kind = .microphone
        case .builtInReceiver: kind = .receiver
        case .builtInSpeaker: kind = .speaker
        case .headphones, .headsetMic: kind = .headset
        case .bluetoothHFP, .bluetoothLE, .bluetoothA2DP: kind = .bluetooth
        case .carAudio: kind = .car
        case .usbAudio: kind = .usb
        default: kind = .other
        }
    }
}
#endif
