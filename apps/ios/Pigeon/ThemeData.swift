import Foundation

/// A saved choice, appearance invalidation, reconnect or lifted media restriction can resume lazy work.
struct ThemeLoadKey: Equatable {
    let id: Int?
    let revision: Int
    let session: Int?
    let online, sparing, active: Bool
}

struct ThemePictureKey: Equatable {
    let address: String
    let load: ThemeLoadKey
}

/// The bridge's TSV rows, shared by the saved catalog, sync's custom themes and `one_theme`.
struct ThemeData: Identifiable, Equatable {
    struct Colors: Equatable {
        let plain: Int
        let own, other, back: [Int]
        let picture: String
        /// Header, title, subtitle, buttons, composer, composer buttons, field, sent text, received text.
        let parts: [Int]
    }
    let id: Int
    let name: String
    let light, dark: Colors
    let partial: Bool

    init?(_ line: String) {
        let fields = line.components(separatedBy: "\t")
        guard line.utf8.count <= 32_768, fields.count == 14 || fields.count == 12,
              let id = Int(fields[0]), id > 0 else { return nil }
        let count = fields.count == 14 ? 6 : 5
        func numbers(_ text: String, limit: Int) -> [Int]? {
            if text.isEmpty { return [] }
            // The core also accepts the trailing comma in older cached gradients.
            var pieces = text.split(separator: ",", omittingEmptySubsequences: false)
            while pieces.last?.isEmpty == true { pieces.removeLast() }
            var values: [Int] = []
            for piece in pieces.prefix(limit) {
                guard let value = Int32(piece) else { return nil }
                values.append(Int(value))
            }
            return values
        }
        func colors(_ at: Int) -> Colors? {
            guard let plain = Int32(fields[at]), plain != 0,
                  let own = numbers(fields[at + 1], limit: 16),
                  let other = numbers(fields[at + 2], limit: 16),
                  let back = numbers(fields[at + 3], limit: 16),
                  let parts = numbers(count == 6 ? fields[at + 5] : "", limit: 9) else { return nil }
            return Colors(plain: Int(plain), own: own, other: other, back: back, picture: fields[at + 4],
                          parts: parts + Array(repeating: 0, count: 9 - parts.count))
        }
        guard let light = colors(2), let dark = colors(2 + count) else { return nil }
        self.id = id
        name = fields[1].trimmingCharacters(in: .whitespacesAndNewlines)
        self.light = light
        self.dark = dark
        partial = count == 5
    }

    static func list(_ lines: [String]) -> [Self] {
        var result: [Self] = [], positions: [Int: Int] = [:]
        for line in lines.prefix(512) {
            guard let theme = Self(line) else { continue }
            if let at = positions[theme.id] { result[at] = theme }
            else { positions[theme.id] = result.count; result.append(theme) }
        }
        return result
    }

    var label: String { name.isEmpty ? "Custom theme" : name }

    /// An opaque cache key; signed download addresses never become file names.
    static func pictureName(_ address: String) -> String {
        var hash: UInt64 = 14_695_981_039_346_656_037
        for byte in address.utf8 { hash = (hash ^ UInt64(byte)) &* 1_099_511_628_211 }
        return String(hash, radix: 16) + ".image"
    }
}

/// Theme colors follow the same named-color and contrast rules as messenger-app's `look.rs`.
/// Keeping this free of SwiftUI lets host tests exercise the actual colors a chat displays.
struct ThemePalette: Equatable {
    struct Fill: Equatable { var colors: [Int]; var ink: Int }
    let own: Fill
    let other: Fill?
    let back: [Int]
    let picture: String
    let bar, barInk, barDetail, keys: Int
    /// Composer bar, its text and controls, then the field and its text, hint and controls.
    let foot, footInk, footDetail, footKeys: Int
    let field, fieldInk, fieldHint, fieldKeys, mention: Int
    let groundInk: Int
    let coloredBar: Bool

    static let white = 0xffffffff, black = 0xff000000

    init(_ colors: ThemeData.Colors, dark: Bool) {
        func part(_ at: Int, _ under: Int, _ fallback: Int) -> Int {
            let value = colors.parts[at]
            return value == 0 ? fallback : Self.over(value, under, (value >> 24) & 255)
        }
        func named(_ at: Int, _ under: Int, _ fallback: Int, _ enough: Double) -> Int {
            Self.legible(part(at, under, fallback), on: under, enough: colors.parts[at] == 0 ? enough : 1.5)
        }
        let sent = colors.own.isEmpty ? [colors.plain] : colors.own
        let ownText = colors.parts[7] == 0 ? Self.white : colors.parts[7]
        own = Self.fill(sent, named: ownText)
        other = colors.other.isEmpty ? nil : Self.fill(colors.other, named: colors.parts[8])
        back = colors.back.map(Self.whole)
        picture = colors.picture
        let behind = back.first ?? (dark ? 0xff1f1f1f : Self.white)
        bar = part(0, behind, behind)
        barInk = named(1, bar, Self.better([bar]), 4.5)
        barDetail = named(2, bar, Self.over(barInk, bar, 180), 4.5)
        keys = named(3, bar, own.colors[0], 3)
        foot = part(4, behind, behind)
        footInk = Self.better([foot])
        footDetail = Self.legible(Self.over(footInk, foot, 160), on: foot, enough: 4.5)
        footKeys = named(5, foot, keys, 3)
        field = part(6, foot, Self.over(footInk, foot, 20))
        fieldInk = Self.better([field])
        fieldHint = Self.legible(Self.over(fieldInk, field, 160), on: field, enough: 4.5)
        // A field can have a different ground from its bar. Names are text, even when they use the controls' hue.
        fieldKeys = Self.legible(footKeys, on: field, enough: colors.parts[5] == 0 ? 3 : 1.5)
        mention = Self.legible(footKeys, on: field, enough: 4.5)
        coloredBar = !back.isEmpty || !picture.isEmpty || colors.parts[0] != 0
        let title = colors.parts[1]
        let preferred = Self.luminance(title) > 0.18 ? Self.white : Self.black
        let ground = back.isEmpty ? [bar] : back
        groundInk = (title >> 24 & 255) >= 128 && Self.lowest(preferred, ground) >= 1.5
            ? preferred : Self.better(ground)
    }

    static func whole(_ color: Int) -> Int { color & 0xffffff | 0xff000000 }

    static func fill(_ values: [Int], named: Int = 0) -> Fill {
        let stops = (values.isEmpty ? [0xff0064e0] : values).map(whole)
        if named >> 24 & 255 >= 128, lowest(named, stops) >= 1.5 {
            return Fill(colors: stops, ink: whole(named))
        }
        for ink in [white, 0xff111111, black] where lowest(ink, stops) >= 4.5 {
            return Fill(colors: stops, ink: ink)
        }
        func least(_ end: Int, _ ink: Int) -> Int {
            var fails = 0, reads = 255
            while reads - fails > 1 {
                let half = (fails + reads) / 2
                if lowest(ink, stops.map { over(end, $0, half) }) >= 4.5 { reads = half } else { fails = half }
            }
            return reads
        }
        let darker = least(black, white), lighter = least(white, 0xff111111)
        let darken = darker <= lighter
        return Fill(colors: stops.map { over(darken ? black : white, $0, darken ? darker : lighter) },
                    ink: darken ? white : 0xff111111)
    }

    static func better(_ stops: [Int]) -> Int { lowest(white, stops) >= lowest(black, stops) ? white : black }

    static func over(_ color: Int, _ under: Int, _ strength: Int) -> Int { mix(under, color, Double(strength) / 255) }

    private static func mix(_ from: Int, _ to: Int, _ part: Double) -> Int {
        [0, 8, 16].reduce(0xff000000) { out, shift in
            let a = Double(from >> shift & 255), b = Double(to >> shift & 255)
            return out | Int((a + (b - a) * part).rounded()) << shift
        }
    }

    private static func legible(_ color: Int, on ground: Int, enough: Double) -> Int {
        let end = better([ground])
        return (0...20).map { over(end, color, 255 * $0 / 20) }.first { contrast($0, ground) >= enough } ?? end
    }

    /// Check between gradient stops too; contrasting ends can cross an unreadable middle.
    static func lowest(_ ink: Int, _ stops: [Int]) -> Double {
        var result = stops.first.map { contrast(ink, $0) } ?? 21
        for (from, to) in zip(stops, stops.dropFirst()) {
            let steps = max(1, [0, 8, 16].map { abs((from >> $0 & 255) - (to >> $0 & 255)) }.max() ?? 1)
            var before = from
            for step in 1...steps {
                let next = mix(from, to, Double(step) / Double(steps))
                for high in [false, true] {
                    let corner = [0, 8, 16].reduce(0) { out, shift in
                        let a = before >> shift & 255, b = next >> shift & 255
                        return out | (high ? max(a, b) : min(a, b)) << shift
                    }
                    result = min(result, contrast(ink, corner))
                }
                before = next
            }
        }
        return result
    }

    static func contrast(_ a: Int, _ b: Int) -> Double {
        let one = luminance(a), two = luminance(b)
        return (max(one, two) + 0.05) / (min(one, two) + 0.05)
    }

    private static let linear: [Double] = (0...255).map { channel in
        let value = Double(channel) / 255
        return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
    }
    private static func luminance(_ color: Int) -> Double {
        0.2126 * linear[color >> 16 & 255] + 0.7152 * linear[color >> 8 & 255] + 0.0722 * linear[color & 255]
    }
}
