import SwiftUI

/// The themes of the chats: what each one named, and how it looks in light and dark.
@MainActor final class Looks: ObservableObject {
    struct Theme: Identifiable, Equatable {
        struct Colors: Equatable { let plain: Int; let own, other, back: [Int]; let picture: String; let parts: [Int] }
        let id: Int, name: String, light: Colors, dark: Colors
    }

    weak var model: Model?
    @Published private(set) var themes: [Theme] = []
    @Published private(set) var pictures: [String: UIImage] = [:]
    @Published private(set) var reading = false
    /// The photo behind the chat that was opened last.
    @Published private(set) var photo: (name: String, image: UIImage)?
    private var asked = Set<String>(), refreshed = false
    private var folder: URL?

    /// Photos lie in the folder of the account, which is not backed up and goes at sign-out.
    func open(_ account: URL) {
        folder = account.appendingPathComponent("chat-photos")
        if let folder { try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }
    }

    func close() { (themes, pictures, asked, refreshed, photo, folder) = ([], [:], [], false, nil, nil) }

    /// Keeps a smaller copy of a photo and says its name.
    func keepPhoto(_ data: Data) async -> String? {
        guard let folder, let image = await Pictures.load(data, edge: 2400), let jpeg = image.jpegData(compressionQuality: 0.88) else { return nil }
        let name = UUID().uuidString + ".jpg"
        guard (try? jpeg.write(to: folder.appendingPathComponent(name), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])) != nil else { return nil }
        return name
    }

    func dropPhoto(_ name: String) {
        if photo?.name == name { photo = nil }
        if let folder { try? FileManager.default.removeItem(at: folder.appendingPathComponent(name)) }
    }

    func showPhoto(_ name: String) async {
        guard !name.isEmpty, photo?.name != name, let folder else { return }
        guard let image = await Pictures.load(folder.appendingPathComponent(name), edge: 2400), !Task.isCancelled else { return }
        photo = (name, image)
    }

    /// The list kept on this device first. The server's only when a theme is missing from it or it is to be chosen from.
    func load(needing id: Int? = nil, choosing: Bool = false) async {
        guard let model else { return }
        if themes.isEmpty, let kept = try? await model.ask("themes", ["refresh": false]) { read(kept) }
        let missing = id.map { id in id > 0 && !themes.contains { $0.id == id } } ?? false
        guard missing || choosing, !refreshed, !reading, model.online else { return }
        reading = true
        defer { reading = false }
        if let fresh = try? await model.ask("themes", ["refresh": true], slow: true) { refreshed = true; read(fresh) }
    }

    private func read(_ answer: Row) {
        let found = (answer["lines"] as? [String] ?? []).compactMap(Self.theme)
        if !found.isEmpty { themes = found }
    }

    private static func theme(_ line: String) -> Theme? {
        let fields = line.components(separatedBy: "\t")
        guard fields.count == 14, let id = Int(fields[0]), id > 0 else { return nil }
        func numbers(_ field: String) -> [Int] { field.split(separator: ",").compactMap { Int($0) } }
        func colors(_ at: Int) -> Theme.Colors? {
            guard let plain = Int(fields[at]), plain != 0 else { return nil }
            return Theme.Colors(plain: plain, own: numbers(fields[at + 1]), other: numbers(fields[at + 2]), back: numbers(fields[at + 3]),
                                picture: fields[at + 4], parts: numbers(fields[at + 5]))
        }
        guard let light = colors(2), let dark = colors(8) else { return nil }
        return Theme(id: id, name: fields[1], light: light, dark: dark)
    }

    func want(_ address: String) {
        guard !address.isEmpty, pictures[address] == nil, asked.insert(address).inserted, let model else { return }
        Task {
            let to = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: to) }
            guard (try? await model.ask("theme_picture", ["address": address, "to": to.path], slow: true)) != nil,
                  let image = await Pictures.load(to, edge: 1600) else { asked.remove(address); return }
            pictures[address] = image
        }
    }
}

/// How one chat looks: its bubbles, their words and what lies behind them.
struct Look: Equatable {
    struct Fill: Equatable { var colors: [Int]; var ink: Int }

    var own: Fill
    var other: Fill?
    var back: [Int] = []
    var picture = ""
    /// A photo of the person's own, on this device.
    var photo = ""
    var emoji = "👍"

    var accent: Color { Color(argb: own.colors[0]) }
    var ownInk: Color { Color(argb: own.ink) }
    var otherInk: Color { other.map { Color(argb: $0.ink) } ?? .primary }
    /// Words straight on the background.
    var groundInk: Color { back.isEmpty ? .secondary : Color(argb: Self.better(back)).opacity(0.85) }
    var plain: Bool { back.isEmpty && picture.isEmpty }

    static let usual = Look(own: Fill(colors: [0xff0064e0], ink: white))
    static let white = 0xffffffff, black = 0xff000000

    init(own: Fill) { self.own = own }

    init(_ theme: Looks.Theme, dark: Bool) {
        let colors = dark ? theme.dark : theme.light
        own = Self.fill(colors.own.isEmpty ? [colors.plain] : colors.own)
        other = colors.other.isEmpty ? nil : Self.fill(colors.other)
        back = colors.back.map(Self.whole)
        picture = colors.picture
    }

    /// One color of our own bubbles, as an older chat colors them.
    init(color: Int) { own = Self.fill([color]) }

    static let colors = [(0x0060df, "Ocean blue"), (0x7436c9, "Violet"), (0xb62061, "Berry"), (0x006c58, "Pine"), (0xb3410a, "Sunset"), (0x343a48, "Graphite")]

    /// The same with a photo behind the messages. It is dimmed, and white words go on it.
    func over(photo: String) -> Look {
        var look = self
        (look.back, look.picture, look.photo) = ([0xff2a2a2a], "", photo)
        return look
    }

    private static func whole(_ color: Int) -> Int { color & 0xffffff | 0xff000000 }

    /// These colors with the words that read on all of them. Where none do, the colors give way.
    private static func fill(_ stops: [Int]) -> Fill {
        var stops = stops.map(whole)
        for _ in 0..<20 {
            for ink in [white, 0xff111111] where lowest(ink, stops) >= 4.5 { return Fill(colors: stops, ink: ink) }
            stops = stops.map { mix($0, black, 0.05) }
        }
        return Fill(colors: stops, ink: better(stops))
    }

    static func better(_ stops: [Int]) -> Int { lowest(white, stops) >= lowest(black, stops) ? white : black }

    private static func lowest(_ ink: Int, _ stops: [Int]) -> Double { stops.map { contrast(ink, $0) }.min() ?? 1 }

    private static func mix(_ a: Int, _ b: Int, _ part: Double) -> Int {
        [0, 8, 16].reduce(0xff000000) { out, shift in
            let from = Double(a >> shift & 0xff), to = Double(b >> shift & 0xff)
            return out | Int((from + (to - from) * part).rounded()) << shift
        }
    }

    private static func contrast(_ a: Int, _ b: Int) -> Double {
        func light(_ color: Int) -> Double {
            let parts = [16, 8, 0].map { shift -> Double in
                let value = Double(color >> shift & 0xff) / 255
                return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
            }
            return 0.2126 * parts[0] + 0.7152 * parts[1] + 0.0722 * parts[2]
        }
        let one = light(a), two = light(b)
        return (max(one, two) + 0.05) / (min(one, two) + 0.05)
    }
}

extension Color {
    static let pigeon = Color(red: 0, green: 100 / 255, blue: 224 / 255)
    static let incoming = Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(white: 0.2, alpha: 1) : UIColor(red: 239 / 255, green: 240 / 255, blue: 242 / 255, alpha: 1) })

    init(argb: Int) {
        self.init(red: Double(argb >> 16 & 0xff) / 255, green: Double(argb >> 8 & 0xff) / 255, blue: Double(argb & 0xff) / 255)
    }
}
