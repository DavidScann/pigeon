#if DEMO
import SwiftUI

/// Made-up pictures and lengths for the made-up inbox.
enum Demo {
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
