import SwiftUI
import UniformTypeIdentifiers

/// The field a message is typed in. It knows the names in the text and takes files from the clipboard.
struct MessageBox: UIViewRepresentable {
    @Binding var text: String
    @Binding var mentions: [Keep.Mention]
    /// What follows an "@" being typed, or nil.
    @Binding var query: String?
    @Binding var focused: Bool
    let accent: UIColor
    var ink: UIColor = .label
    var mentionInk: UIColor? = nil
    var scheme: ColorScheme? = nil
    let pasted: ([URL]) -> Void

    /// Puts a name in the place of what was typed after the "@".
    @MainActor final class Hand: ObservableObject {
        fileprivate weak var box: Box?
        fileprivate weak var minder: Minder?

        func name(_ person: String, _ name: String) { minder?.name(person, name) }
        func insert(_ words: String) { box?.insertText(words) }
    }
    let hand: Hand

    func makeCoordinator() -> Minder { Minder(self) }

    func makeUIView(context: Context) -> Box {
        let box = Box()
        box.delegate = context.coordinator
        box.pasted = pasted
        box.font = .preferredFont(forTextStyle: .body)
        box.adjustsFontForContentSizeCategory = true
        box.backgroundColor = .clear
        box.textColor = ink
        box.textContainerInset = UIEdgeInsets(top: 8, left: 12, bottom: 8, right: 8)
        box.textContainer.lineFragmentPadding = 0
        box.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        box.accessibilityLabel = "Message"
        context.coordinator.box = box
        hand.box = box
        hand.minder = context.coordinator
        context.coordinator.show(text, mentions)
        return box
    }

    func updateUIView(_ box: Box, context: Context) {
        let minder = context.coordinator
        minder.parent = self
        hand.box = box
        hand.minder = minder
        if box.text != text || minder.shown != mentions || minder.accent != accent || minder.ink != ink || minder.mentionInk != (mentionInk ?? accent)
            || minder.contentSize != box.traitCollection.preferredContentSizeCategory {
            minder.show(text, mentions)
        }
        box.tintColor = accent
        box.overrideUserInterfaceStyle = scheme.map { $0 == .dark ? .dark : .light } ?? .unspecified
        let keyboard: UIKeyboardAppearance = scheme.map { $0 == .dark ? .dark : .light } ?? .default
        if box.keyboardAppearance != keyboard {
            box.keyboardAppearance = keyboard
            if box.isFirstResponder { box.reloadInputViews() }
        }
        if focused != box.isFirstResponder {
            // Not while SwiftUI is updating.
            DispatchQueue.main.async { if focused { box.becomeFirstResponder() } else if box.isFirstResponder { box.resignFirstResponder() } }
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView box: Box, context: Context) -> CGSize? {
        guard let width = proposal.width, width > 0, width < .infinity else { return nil }
        let wanted = box.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        let insets = box.textContainerInset.top + box.textContainerInset.bottom
        // Leave conversation context visible above the keyboard at accessibility text sizes.
        let large = box.traitCollection.preferredContentSizeCategory.isAccessibilityCategory
        let lines: CGFloat = context.environment.verticalSizeClass == .compact ? (large ? 1 : 3) : (large ? 3 : 6)
        let most = (box.font?.lineHeight ?? 20) * lines + insets
        box.isScrollEnabled = wanted > most
        return CGSize(width: width, height: max(44, min(wanted, most)))
    }

    final class Box: UITextView {
        var pasted: ([URL]) -> Void = { _ in }
        private static let pictures: [UTType] = [.gif, .png, .jpeg, .heic, .webP, .image]

        /// The type to take a file in, or nil for words and links, which are typed.
        private static func file(_ types: [String]) -> UTType? {
            let found = types.compactMap { UTType($0) }
            if let picture = pictures.first(where: { found.contains($0) }) { return picture }
            return found.first { type in type.conforms(to: .data) && ![UTType.text, .url, .rtfd, .flatRTFD].contains { type.conforms(to: $0) } }
        }

        override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
            if action == #selector(paste(_:)) {
                let board = UIPasteboard.general
                if board.hasImages || (board.types(forItemSet: nil) ?? []).contains(where: { Self.file($0) != nil }) { return true }
            }
            return super.canPerformAction(action, withSender: sender)
        }

        override func paste(_ sender: Any?) {
            let board = UIPasteboard.general
            let offered = board.hasStrings ? [] : board.itemProviders.compactMap { one in Self.file(one.registeredTypeIdentifiers).map { (one, $0) } }
            guard !offered.isEmpty else { super.paste(sender); return }
            let all = DispatchGroup(), done = pasted
            var files = [URL?](repeating: nil, count: offered.count)
            for (at, (one, type)) in offered.enumerated() {
                all.enter()
                one.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, _ in
                    // The file is gone after this.
                    let copy = url.flatMap { Saving.copy($0) }
                    DispatchQueue.main.async { files[at] = copy; all.leave() }
                }
            }
            all.notify(queue: .main) {
                let read = files.compactMap { $0 }
                if read.count < files.count { Toast.say(read.isEmpty ? "Couldn’t read this." : "Couldn’t read everything you pasted.") }
                done(read)
            }
        }
    }

    @MainActor final class Minder: NSObject, UITextViewDelegate {
        var parent: MessageBox
        weak var box: Box?
        fileprivate(set) var shown: [Keep.Mention] = []
        fileprivate var accent: UIColor?
        fileprivate var ink: UIColor?
        fileprivate var mentionInk: UIColor?
        fileprivate var contentSize: UIContentSizeCategory?

        init(_ parent: MessageBox) { self.parent = parent }

        /// Where the one sign just typed ends.
        private var typed: Int?
        /// The text once the sign after a new emoji is deleted, and what that emoji was typed as.
        private var turned: (after: String, at: NSRange, given: String)?

        /// Turns the emoticon before a space or sign just typed into its emoji, or back when that is deleted at once.
        private func turn(_ box: UITextView) -> Bool {
            let last = turned, end = typed, words = box.text as NSString
            (turned, typed) = (nil, nil)
            if let last, last.after == box.text { put(last.given, last.at, box, cursor: last.at.location + (last.given as NSString).length); return true }
            guard let end, end <= words.length, box.markedTextRange == nil, box.selectedRange == NSRange(location: end, length: 0),
                  let (range, emoji) = Emoticons.found(words.substring(to: end), closed: true, shown) else { return false }
            let given = NSRange(location: range.location, length: range.length + 1), length = (emoji as NSString).length
            turned = (words.replacingCharacters(in: given, with: emoji), NSRange(location: range.location, length: length), words.substring(with: given))
            put(emoji, range, box, cursor: end + length - range.length)
            return true
        }

        private func put(_ words: String, _ range: NSRange, _ box: UITextView, cursor: Int) {
            let text = (box.text as NSString).replacingCharacters(in: range, with: words)
            show(text, Emoticons.moved(shown, range, (words as NSString).length))
            box.selectedRange = NSRange(location: cursor, length: 0)
        }

        private var usual: [NSAttributedString.Key: Any] { [.font: UIFont.preferredFont(forTextStyle: .body, compatibleWith: box?.traitCollection), .foregroundColor: parent.ink] }

        /// Shows this text with its names.
        func show(_ text: String, _ mentions: [Keep.Mention]) {
            guard let box, box.markedTextRange == nil else { return }
            let drawn = NSMutableAttributedString(string: text, attributes: usual)
            for one in mentions where one.at >= 0 && one.at + one.length <= drawn.length {
                drawn.addAttributes([.foregroundColor: parent.mentionInk ?? parent.accent, .font: UIFont.preferredFont(forTextStyle: .headline, compatibleWith: box.traitCollection)], range: NSRange(location: one.at, length: one.length))
            }
            let place = box.selectedRange, whole = box.text != text
            box.attributedText = drawn
            let start = min(place.location, drawn.length)
            box.selectedRange = whole ? NSRange(location: drawn.length, length: 0) : NSRange(location: start, length: min(place.length, drawn.length - start))
            box.typingAttributes = usual
            (shown, accent, ink, mentionInk) = (mentions, parent.accent, parent.ink, parent.mentionInk ?? parent.accent)
            contentSize = box.traitCollection.preferredContentSizeCategory
        }

        /// Keeps the names whose words an edit left alone, and moves those behind it.
        func textView(_ box: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
            let moved = (text as NSString).length - range.length
            shown = shown.compactMap { one in
                if one.at + one.length <= range.location { return one }
                if one.at >= range.location + range.length { var one = one; one.at += moved; return one }
                return nil
            }
            box.typingAttributes = usual
            typed = range.length == 0 && (text as NSString).length == 1 ? range.location + 1 : nil
            return true
        }

        func textViewDidChange(_ box: UITextView) {
            // Autocorrection can change text without asking, so what a name covers must still start with "@".
            let words = box.text as NSString
            shown = shown.filter { $0.at + $0.length <= words.length && words.substring(with: NSRange(location: $0.at, length: 1)) == "@" }
            if turn(box) { (parent.text, parent.mentions) = (box.text, shown); look(box); return }
            parent.text = box.text
            if parent.mentions != shown {
                parent.mentions = shown
                show(box.text, shown)
            }
            look(box)
        }

        func textViewDidChangeSelection(_ box: UITextView) { look(box) }
        func textViewDidBeginEditing(_ box: UITextView) { if !parent.focused { parent.focused = true } }
        func textViewDidEndEditing(_ box: UITextView) { if parent.focused { parent.focused = false } }

        /// An "@" at the start of a word on the line of the cursor, not far back.
        private func asked(_ box: UITextView) -> NSRange? {
            let words = box.text as NSString, cursor = box.selectedRange.location
            guard box.selectedRange.length == 0, cursor > 0, cursor <= words.length else { return nil }
            var at = cursor - 1
            while at >= 0 && cursor - at <= 30 {
                let sign = words.substring(with: NSRange(location: at, length: 1))
                if sign == "\n" { return nil }
                if sign == "@" {
                    if at > 0, words.substring(with: NSRange(location: at - 1, length: 1)).rangeOfCharacter(from: .whitespacesAndNewlines.union(.init(charactersIn: "([{\"'“‘"))) == nil { return nil }
                    if shown.contains(where: { $0.at <= at && at < $0.at + $0.length }) { return nil }
                    if cursor > at + 1, words.substring(with: NSRange(location: at + 1, length: 1)) == " " { return nil }
                    return NSRange(location: at, length: cursor - at)
                }
                at -= 1
            }
            return nil
        }

        private func look(_ box: UITextView) {
            let now = asked(box).map { (box.text as NSString).substring(with: NSRange(location: $0.location + 1, length: $0.length - 1)) }
            if parent.query != now { DispatchQueue.main.async { [self] in parent.query = now } }
        }

        func name(_ person: String, _ name: String) {
            guard let box, let range = asked(box) else { return }
            let label = "@" + name, words = box.text as NSString, length = (label as NSString).length
            let text = words.replacingCharacters(in: range, with: label + " ")
            let moved = length + 1 - range.length
            var next = shown.map { one -> Keep.Mention in var one = one; if one.at >= range.location { one.at += moved }; return one }
            next.append(Keep.Mention(person: person, at: range.location, length: length))
            next.sort { $0.at < $1.at }
            show(text, next)
            box.selectedRange = NSRange(location: range.location + length + 1, length: 0)
            parent.text = text
            parent.mentions = next
            parent.query = nil
        }
    }
}
