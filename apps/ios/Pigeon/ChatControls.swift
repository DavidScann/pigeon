import Foundation

/// Local notification choices and Messenger's account mute are independent settings.
enum ChatMuteScope: String, CaseIterable, Identifiable {
    case device, account
    var id: String { rawValue }
    var title: String { self == .device ? "On this device only" : "On your account (all devices)" }

    func action(muted: Bool) -> String {
        let action = muted ? "Unmute" : "Mute"
        return self == .device ? "\(action) messages on this device only" : "\(action) on your account (all devices)"
    }

    static func summary(device: Bool, account: Bool) -> String? {
        if device && account { return "Muted on this device and on your account" }
        if device { return "Muted on this device" }
        return account ? "Muted on your account (all devices)" : nil
    }
}

/// Rust's chat setting is lifetime seconds shifted left once, with the after-seen bit last.
struct ChatExpiry: Equatable, Identifiable {
    let setting: Int
    static let off = ChatExpiry(-1)
    static let day = ChatExpiry(86_400 << 1)

    init(_ setting: Int) { self.setting = setting >= 0 && setting >> 1 > 0 ? setting : -1 }
    var id: Int { setting }
    var seconds: Int { setting < 0 ? 0 : setting >> 1 }
    var afterSeen: Bool { setting >= 0 && setting & 1 != 0 }
    var label: String { seconds == 0 ? "Off" : afterSeen ? "After being seen" : Words.length(seconds) }

    var notice: String? {
        guard seconds > 0 else { return nil }
        return afterSeen ? "Messages disappear after being seen" : "Messages disappear after \(Words.length(seconds))"
    }

    /// Match Android's offered settings. A different current value stays visible, without a
    /// write action: the send API takes seconds alone and cannot preserve after-seen mode.
    var choices: [ChatExpiry] { self == .off || self == .day ? [.off, .day] : [.off, .day, self] }
    var secondsToSend: Int? { self == .off ? 0 : self == .day ? 86_400 : nil }

    static func notice(setting: Int, disappearing: Bool) -> String? {
        ChatExpiry(setting).notice ?? (disappearing ? "Disappearing messages are on for this chat." : nil)
    }
}
