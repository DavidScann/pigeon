import Combine
import SwiftUI

/// Swipe to reply, hold and double tap on the messages of a list. They sit on the list's own scroll view, so
/// scrolling, taps and these never get in each other's way.
@MainActor final class Touches: NSObject, ObservableObject, UIGestureRecognizerDelegate {
    /// A horizontal drag can update 120 times per second. Only the pulled bubble
    /// needs a new offset. Leave the chat, composer and other rows untouched.
    fileprivate let movement = CurrentValueSubject<(id: String, by: CGFloat)?, Never>(nil)
    var reply: (String) -> Void = { _ in }
    var hold: (String) -> Void = { _ in }
    var twice: (String) -> Void = { _ in }
    /// A hold beside the messages.
    var ground: () -> Void = {}
    fileprivate let marks = NSHashTable<Mark>.weakObjects()
    private weak var list: UIScrollView?
    private var ready = false
    private lazy var pan = UIPanGestureRecognizer(target: self, action: #selector(panned))

    fileprivate func attach(_ view: UIScrollView) {
        guard list !== view else { return }
        list = view
        pan.delegate = self
        pan.maximumNumberOfTouches = 1
        view.addGestureRecognizer(pan)
        // Scrolling waits only until this knows that the finger does not go sideways.
        view.panGestureRecognizer.require(toFail: pan)
        let held = UILongPressGestureRecognizer(target: self, action: #selector(held))
        held.minimumPressDuration = 0.35
        view.addGestureRecognizer(held)
        let double = UITapGestureRecognizer(target: self, action: #selector(doubled))
        double.numberOfTapsRequired = 2
        double.delaysTouchesEnded = false
        view.addGestureRecognizer(double)
    }

    private func find(_ touch: UIGestureRecognizer, slack: CGFloat = 0, moved: CGPoint = .zero) -> String? {
        let now = touch.location(in: nil), point = CGPoint(x: now.x - moved.x, y: now.y - moved.y)
        return marks.allObjects.first { mark in
            guard mark.window != nil else { return false }
            return mark.convert(mark.bounds, to: nil).insetBy(dx: -slack, dy: -slack).contains(point)
        }?.id
    }

    /// The message a swipe began on. Beside the messages there is nothing to pull.
    private func start(_ pan: UIPanGestureRecognizer) -> String? { find(pan, slack: 8, moved: pan.translation(in: nil)) }

    /// A swipe to the right that is not mostly up or down. It may well be slanted.
    func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
        guard gesture === pan else { return true }
        let speed = pan.velocity(in: nil), way = pan.translation(in: nil)
        // The edge belongs to going back.
        guard pan.location(in: nil).x - way.x > 24 else { return false }
        return speed.x > 0 && abs(speed.x) > abs(speed.y) * 0.8 && start(pan) != nil
    }

    @objc private func panned() {
        switch pan.state {
        case .began:
            ready = false
            if let id = start(pan) { movement.send((id, 0)) }
        case .changed:
            guard let id = movement.value?.id else { return }
            let way = max(0, pan.translation(in: nil).x), by = way < 72 ? way : 72 + (way - 72) * 0.2
            movement.send((id, by))
            if (by >= 44) != ready {
                ready.toggle()
                if ready { UIImpactFeedbackGenerator(style: .medium).impactOccurred() }
            }
        case .ended, .cancelled, .failed:
            if pan.state == .ended, ready, let id = movement.value?.id { reply(id) }
            withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { movement.send(nil) }
        default: break
        }
    }

    @objc private func held(_ gesture: UILongPressGestureRecognizer) {
        guard gesture.state == .began else { return }
        let id = find(gesture)
        // Close beside a message is a miss, and not meant for the ground.
        if id == nil, find(gesture, slack: 12) != nil { return }
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        if let id { hold(id) } else { ground() }
    }

    @objc private func doubled(_ gesture: UITapGestureRecognizer) { if let id = find(gesture) { twice(id) } }

    fileprivate final class Mark: UIView {
        var id = ""
        weak var touches: Touches?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            guard window != nil else { return }
            var above = superview
            while let view = above, !(view is UIScrollView) { above = view.superview }
            if let list = above as? UIScrollView { touches?.attach(list) }
        }
    }

    /// Lies behind a message, so that touches find it.
    struct Place: UIViewRepresentable {
        let id: String
        let touches: Touches

        func makeUIView(context: Context) -> UIView {
            let mark = Mark()
            mark.isUserInteractionEnabled = false
            mark.touches = touches
            mark.id = id
            touches.marks.add(mark)
            return mark
        }

        func updateUIView(_ view: UIView, context: Context) { (view as? Mark)?.id = id }
    }
}

/// Moves a message along with the finger.
struct Pulled<Content: View>: View {
    @EnvironmentObject private var touches: Touches
    let id: String
    @ViewBuilder let content: Content

    @State private var by: CGFloat = 0

    var body: some View {
        content.offset(x: by).background(alignment: .leading) {
            if by > 0 {
                Image(systemName: "arrowshape.turn.up.left.fill").font(.system(size: 15)).foregroundStyle(.secondary)
                    .frame(width: 32, height: 32).background(Color.incoming, in: Circle())
                    .scaleEffect(min(1, by / 44)).opacity(min(1, by / 44)).padding(.leading, 6)
            }
        }
        .onReceive(touches.movement) { movement in
            let offset = movement?.id == id ? movement?.by ?? 0 : 0
            if offset != by { by = offset }
        }
        .onChange(of: id) { _ in by = 0 }
    }
}
