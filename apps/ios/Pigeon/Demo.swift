#if DEMO
import SwiftUI

/// Made-up pictures and lengths for the made-up inbox.
enum Demo {
    /// Additional fixtures for simulator tests only. No real session is created and
    /// no PIN, post or change to anyone else's chat can be submitted here.
    @MainActor static func read(_ operation: String, _ fields: [String: Any?], account: String) throws -> Row? {
        let args = ProcessInfo.processInfo.arguments
        switch operation {
        case "restore_state":
            if args.contains("-demo-pin") || args.contains("restore") { return ["stage": 2, "tries": 8] }
            return ["stage": 3]
        case "restore_pin", "restore_settle", "restore_look": return ["started": false]
        case "older": return ["state": 3]
        case "story_tray":
            return ["lines": ["7\tMaya Chen\t1\t0", "9\tAlex Rivera\t1\t0", "12\tSofia Martins\t1\t0"]]
        case "story_own": return ["lines": ["\(account)\tRobin Hale\t0\t1"], "stories_loaded": true, "notes_loaded": true]
        case "story_cards":
            let asked = fields["people"] as? [String] ?? []
            let at = Int(Date().timeIntervalSince1970) - 480
            let cards = ["7\tcoffee\t\(at)\t0\t0\tnote\t\t\t\tCoffee at ten? ☕️",
                         "9\thills\t\(at)\t0\t0\tphoto\t\t\t\t",
                         "12\tweekend\t\(at)\t0\t0\tnote\t\t\t\tWeekend mode 🌻"]
            return ["lines": cards.filter { line in asked.contains(where: { line.hasPrefix($0 + "\t") }) }]
        case "story_file":
            guard fields["story"] as? String == "hills", let file = fields["to"] as? String else { return nil }
            let photo = picture(Message(["id": "story", "kind": "Image"], me: account))
            try photo.jpegData(compressionQuality: 0.9)?.write(to: URL(fileURLWithPath: file))
            return ["ok": true]
        case "story_audience": return ["name": "Friends", "about": ""]
        case "note_audience": return ["audience": "FRIENDS"]
        case "worn_themes": return ["lines": [String]()]
        case "themes":
            guard fields["refresh"] as? Bool == true else { return ["lines": [String]()] }
            return ["lines": [theme(777, "Blue hour", 0x284dbf, 0x6539bb, 0xdeeaff, 0xf5e9ff),
                              theme(779, "Rose garden", 0xa3205c, 0x933747, 0xffeeee, 0xffe2ed)]]
        case "one_theme":
            guard fields["theme"] as? Int == 778 else { return nil }
            return ["lines": [theme(778, "Sea glass", 0x007670, 0x175da3, 0xd0f2ec, 0xe6edff)]]
        default: return nil
        }
    }

    private static func theme(_ id: Int, _ name: String, _ a: Int, _ b: Int, _ c: Int, _ d: Int) -> String {
        func color(_ rgb: Int) -> String { String(Int32(truncatingIfNeeded: 0xff000000 | rgb)) }
        let bubble = color(a) + "," + color(b)
        return [String(id), name, color(a), bubble, "-1", color(c) + "," + color(d), "", "",
                color(b), bubble, color(0x303642), color(0x17222c) + "," + color(0x221d2f), "", ""].joined(separator: "\t")
    }

    static func facts(_ message: Message) -> Media.Facts {
        Media.Facts(encrypted: true, gif: false, size: 48_000, seconds: message.kind == .video ? 14 : 9,
                    bars: (0..<48).map { 18 + Int(70 * abs(sin(Double($0) * 0.55) * cos(Double($0) * 0.17))) }, parts: [])
    }

    /// A sun over hills, in colors of its own.
    static func picture(_ message: Message) -> UIImage {
        let seed = message.id.unicodeScalars.reduce(0) { $0 + Int($1.value) }, hue = CGFloat(seed * 47 % 100) / 100
        let size = seed % 2 == 0 ? CGSize(width: 600, height: 760) : CGSize(width: 760, height: 560)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { context in
            let sky = [UIColor(hue: hue, saturation: 0.45, brightness: 0.95, alpha: 1).cgColor, UIColor(hue: hue + 0.08, saturation: 0.25, brightness: 1, alpha: 1).cgColor]
            if let gradient = CGGradient(colorsSpace: nil, colors: sky as CFArray, locations: nil) {
                context.cgContext.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: 0, y: size.height), options: [])
            }
            UIColor.white.withAlphaComponent(0.85).setFill()
            UIBezierPath(ovalIn: CGRect(x: size.width * 0.62, y: size.height * 0.18, width: 110, height: 110)).fill()
            for step in 0..<3 {
                let path = UIBezierPath(), top = size.height * (0.5 + CGFloat(step) * 0.15)
                path.move(to: CGPoint(x: 0, y: size.height))
                for x in stride(from: CGFloat(0), through: size.width, by: 10) { path.addLine(to: CGPoint(x: x, y: top + 40 * sin(x / 95 + CGFloat(step * 2 + seed)))) }
                path.addLine(to: CGPoint(x: size.width, y: size.height))
                UIColor(hue: hue + 0.3, saturation: 0.35, brightness: 0.7 - CGFloat(step) * 0.17, alpha: 1).setFill()
                path.fill()
            }
        }
    }
}
#endif
