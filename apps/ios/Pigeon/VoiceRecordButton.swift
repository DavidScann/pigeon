import SwiftUI
import UIKit

/// The microphone stays mounted above the composer, so covering its row does not lose the held finger.
/// UIKit supplies cancelled touches too; DragGesture.onEnded alone misses system cancellations.
struct VoiceRecordButton: UIViewRepresentable {
    struct Place: PreferenceKey {
        static var defaultValue: Anchor<CGRect>? { nil }
        static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) { value = nextValue() ?? value }
    }

    @ObservedObject var recorder: Recorder
    let available: Bool
    let tint: UIColor
    let start: (VoiceRecordState.Mode) -> Void
    let released: (Bool) -> Void

    func makeUIView(context: Context) -> Control { Control() }

    func updateUIView(_ view: Control, context: Context) {
        view.tintColor = tint
        view.symbolSize(context.environment.dynamicTypeSize.isAccessibilitySize ? 25 : 21)
        view.available = available && !recorder.showing
        view.accessibilityTraits = view.available ? .button : [.button, .notEnabled]
        view.presented(recorder.showing)
        view.start = start
        view.released = released
        view.lock = { recorder.lock() }
        view.slide = { recorder.slide(cancel: $0, up: $1) }
        if view.touch.phase == .held && !recorder.holding { view.ended() }
    }

    static func dismantleUIView(_ view: Control, coordinator: ()) { view.cancelTouch() }

    final class Control: UIControl {
        var available = true
        var start: (VoiceRecordState.Mode) -> Void = { _ in }
        var released: (Bool) -> Void = { _ in }
        var lock: () -> Void = {}
        var slide: (Bool, Double) -> Void = { _, _ in }
        fileprivate var touch = VoiceRecordTouch()
        private var origin = CGPoint.zero
        private var timer: Task<Void, Never>?
        private let image = UIImageView(image: UIImage(systemName: "mic.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 21)))
        override var intrinsicContentSize: CGSize { CGSize(width: 44, height: 44) }

        override init(frame: CGRect) {
            super.init(frame: frame)
            isExclusiveTouch = true
            isMultipleTouchEnabled = false
            isAccessibilityElement = true
            accessibilityTraits = .button
            accessibilityLabel = "Record a voice message"
            accessibilityHint = "Tap to record hands free, or hold and release to send. Slide to cancel or slide up to lock."
            accessibilityIdentifier = "voice-record-microphone"
            image.contentMode = .center
            image.isUserInteractionEnabled = false
            addSubview(image)
            NotificationCenter.default.addObserver(self, selector: #selector(cancelTouch), name: UIApplication.willResignActiveNotification, object: nil)
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        deinit { timer?.cancel(); NotificationCenter.default.removeObserver(self) }

        override func layoutSubviews() { super.layoutSubviews(); image.frame = bounds }
        func symbolSize(_ size: CGFloat) { image.preferredSymbolConfiguration = UIImage.SymbolConfiguration(pointSize: size) }

        func presented(_ recording: Bool) {
            // Hide the picture only. Hiding/disabling the control itself would cancel its held touch.
            image.isHidden = recording
            isAccessibilityElement = !recording
        }

        override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
            // New touches reach the recording bar; UIKit still delivers the original touch here until up.
            available ? super.hitTest(point, with: event) : nil
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window == nil { cancelTouch() }
        }

        override func accessibilityActivate() -> Bool {
            guard available else { return false }
            start(.handsFree)
            return true
        }

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
            guard available, UIApplication.shared.applicationState == .active, let point = touches.first?.location(in: nil) else { return }
            // With VoiceOver, the accessibility activation above retains the ordinary tap path.
            guard !UIAccessibility.isVoiceOverRunning else { return }
            origin = point
            touch.down()
            timer?.cancel()
            timer = Task { [weak self] in
                do { try await Task.sleep(nanoseconds: UInt64(VoiceRecordTouch.delay * 1_000_000_000)) } catch { return }
                guard !Task.isCancelled, let self, self.window != nil, self.available,
                      UIApplication.shared.applicationState == .active, self.touch.held() else { return }
                self.start(.held)
                UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            }
        }

        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
            guard let point = touches.first?.location(in: nil) else { return }
            moved(to: point)
        }

        private func moved(to point: CGPoint) {
            let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
            let action = touch.move(towardsStart: Double((origin.x - point.x) * (rtl ? -1 : 1)), up: Double(origin.y - point.y))
            if action == .lock { lock() }
            slide(touch.leaving, touch.upwards)
        }

        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
            timer?.cancel()
            timer = nil
            if let point = touches.first?.location(in: nil) { moved(to: point) }
            switch touch.up() {
            case .tap: if available { start(.handsFree) }
            case .release: released(false)
            case .discard: released(true)
            case .none, .lock: break
            }
        }

        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { cancelTouch() }

        @objc fileprivate func cancelTouch() {
            timer?.cancel()
            timer = nil
            if touch.cancel() == .discard { released(true) }
        }

        fileprivate func ended() { timer?.cancel(); timer = nil; touch.ended() }
    }
}
