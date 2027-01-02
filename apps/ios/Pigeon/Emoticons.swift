import SwiftUI

/// Emoticons such as ":)", which become emoji as they are typed. Which ones is Rust's to know.
enum Emoticons {
    /// The emoticon the words end with, or with `closed` the one before their last sign, and its emoji. None in a name.
    static func found(_ words: String, closed: Bool, _ names: [Keep.Mention]) -> (NSRange, String)? {
        guard Choice.on(Choice.emoticons, or: true) else { return nil }
        let found = Engine.now(["op": "emoticon", "before": words, "closed": closed]), length = found.number("length")
        guard length > 0, let emoji = found.words("emoji") else { return nil }
        let range = NSRange(location: (words as NSString).length - length - (closed ? 1 : 0), length: length)
        return names.contains { $0.at < NSMaxRange(range) && $0.at + $0.length > range.location } ? nil : (range, emoji)
    }

    /// The names after that range, moved to where they are once it has another length.
    static func moved(_ names: [Keep.Mention], _ range: NSRange, _ length: Int) -> [Keep.Mention] {
        names.map { one in var one = one; if one.at >= NSMaxRange(range) { one.at += length - range.length }; return one }
    }
}

/// ":3" and ":v" drawn as the faces Facebook has for them on the web. The text stays as it is, for copying and for
/// others. Unicode has no such faces, so they are drawn here, on a square of 64 units.
enum DrawnFace {
    private static let signs = [":3", ":v", ":V"]

    /// One of them and nothing else.
    static func alone(_ text: String) -> Bool { signs.contains(text.trimmingCharacters(in: .whitespacesAndNewlines)) }

    /// Where each one starts, in UTF-16 units.
    static func places(_ text: String) -> [Int] {
        signs.contains(where: text.contains) ? Engine.now(["op": "drawn", "text": text])["at"] as? [Int] ?? [] : []
    }

    @MainActor private static let drawn: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.countLimit = 32; cache.totalCostLimit = 2 * 1_024 * 1_024
        return cache
    }()

    @MainActor static func image(_ signs: String, _ side: CGFloat) -> UIImage {
        let cat = signs.contains("3"), key = "\(cat) \(side)" as NSString
        if let found = drawn.object(forKey: key) { return found }
        let image = UIGraphicsImageRenderer(size: CGSize(width: side, height: side)).image { _ in
            let unit = side / 64
            func color(_ red: CGFloat, _ green: CGFloat, _ blue: CGFloat) -> UIColor { UIColor(red: red / 255, green: green / 255, blue: blue / 255, alpha: 1) }
            func round(_ x: CGFloat, _ y: CGFloat, _ wide: CGFloat, _ tall: CGFloat) {
                UIBezierPath(ovalIn: CGRect(x: (x - wide) * unit, y: (y - tall) * unit, width: 2 * wide * unit, height: 2 * tall * unit)).fill()
            }
            func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x * unit, y: y * unit) }
            guard cat else {
                func wedge(_ x: CGFloat, _ y: CGFloat, _ radius: CGFloat) {
                    let path = UIBezierPath(arcCenter: at(x, y), radius: radius * unit, startAngle: 28 * .pi / 180, endAngle: 324 * .pi / 180, clockwise: true)
                    path.addLine(to: at(x, y))
                    path.close()
                    path.fill()
                }
                color(0xF2, 0xB6, 0x32).setFill()
                wedge(32, 32, 31)
                color(0xFF, 0xD7, 0x66).setFill()
                wedge(31, 30, 28.5)
                color(0x2B, 0x34, 0x40).setFill()
                round(15.5, 27, 4.5, 4.5)
                round(31, 15.5, 4.5, 4.5)
                return
            }
            color(0xF2, 0xB6, 0x32).setFill()
            round(32, 32, 31, 31)
            color(0xFF, 0xD7, 0x66).setFill()
            round(32, 29.5, 28.5, 28.5)
            color(0x2B, 0x34, 0x40).set()
            round(18, 23.5, 4.5, 6.5)
            round(46, 23.5, 4.5, 6.5)
            let mouth = UIBezierPath()
            mouth.move(to: at(18, 38))
            mouth.addCurve(to: at(32, 41), controlPoint1: at(18, 52), controlPoint2: at(32, 52))
            mouth.addCurve(to: at(46, 38), controlPoint1: at(32, 52), controlPoint2: at(46, 52))
            (mouth.lineWidth, mouth.lineCapStyle, mouth.lineJoinStyle) = (3.4 * unit, .round, .round)
            mouth.stroke()
        }
        drawn.setObject(image, forKey: key, cost: image.cgImage.map { $0.bytesPerRow * $0.height } ?? 0)
        return image
    }

    enum Part: Sendable { case words(AttributedString), face(String) }

    /// Split once alongside data detection, before the row returns to the main actor.
    static func parts(_ words: AttributedString, plain: String) -> [Part] {
        var parts: [Part] = [], from = words.startIndex
        let length = plain.utf16.count
        for place in places(plain) {
            guard place >= 0, place <= length, length - place >= 2,
                  let range = Range(NSRange(location: place, length: 2), in: plain),
                  let at = AttributedString.Index(range.lowerBound, within: words),
                  let end = AttributedString.Index(range.upperBound, within: words), from <= at,
                  !words[at..<end].runs.contains(where: { $0.link != nil }) else { continue }
            if from < at { parts.append(.words(AttributedString(words[from..<at]))) }
            parts.append(.face(String(plain[range])))
            from = end
        }
        if from < words.endIndex { parts.append(.words(AttributedString(words[from...]))) }
        return parts
    }

    /// Assemble prepared pieces only when the input, theme or Dynamic Type changes.
    @MainActor static func text(_ parts: [Part], size: DynamicTypeSize) -> Text {
        if parts.count == 1, case .words(let words) = parts[0] { return Text(words) }
        let category: UIContentSizeCategory
        switch size {
        case .xSmall: category = .extraSmall
        case .small: category = .small
        case .medium: category = .medium
        case .large: category = .large
        case .xLarge: category = .extraLarge
        case .xxLarge: category = .extraExtraLarge
        case .xxxLarge: category = .extraExtraExtraLarge
        case .accessibility1: category = .accessibilityMedium
        case .accessibility2: category = .accessibilityLarge
        case .accessibility3: category = .accessibilityExtraLarge
        case .accessibility4: category = .accessibilityExtraExtraLarge
        case .accessibility5: category = .accessibilityExtraExtraExtraLarge
        @unknown default: category = .large
        }
        let font = UIFont.preferredFont(forTextStyle: .body, compatibleWith: UITraitCollection(preferredContentSizeCategory: category))
        let side = (font.pointSize * 1.2).rounded()
        return parts.reduce(Text("")) { all, part in
            switch part {
            case .words(let words): return all + Text(words)
            case .face(let signs):
                return all + Text(Image(uiImage: image(signs, side))).baselineOffset((font.capHeight - side) / 2).accessibilityLabel(signs)
            }
        }
    }
}
