import Foundation

@main @MainActor enum StickerHistoryTests {
    static func main() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let other = folder.appendingPathComponent("other")
        try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
        let keep = Keep()
        try Data(#"{"searches":["existing"]}"#.utf8).write(to: folder.appendingPathComponent("keep.json"))
        keep.open(folder)
        precondition(keep.saved.stickerFavorites == nil && keep.saved.searches == ["existing"])
        func toggle(_ pair: [String]) {
            keep.change { $0.stickerFavorites = StickerHistory.toggling(pair, in: $0.stickerFavorites ?? []) }
        }
        for index in 0...24 { toggle(["chat", String(index)]) }
        let saved = (1...24).reversed().map { ["chat", String($0)] }
        precondition(keep.saved.stickerFavorites == saved)
        keep.write(); keep.close(); keep.open(other)
        precondition(keep.saved.stickerFavorites == nil)
        toggle(["elsewhere", "1"])
        keep.write(); keep.close(); keep.open(folder)
        precondition(keep.saved.stickerFavorites == saved && keep.saved.searches == ["existing"])
        let rows: [[String: Any]] = (1...30).map { ["thread": "chat", "id": String($0), "at": $0] }
        let history = StickerHistory(rows + rows + [["thread": "chat"], ["thread": "", "id": "A"]])
        precondition(history.recent.map(\.at) == Array((7...30).reversed()))
        precondition(history.favorites([["chat", "1"], ["elsewhere", "1"], ["chat", "missing"], ["chat", "30"]]).map(\.at) == [1, 30])
        toggle(["chat", "20"])
        precondition(keep.saved.stickerFavorites == saved.filter { $0[1] != "20" })
        keep.close()
        print("Sticker history passed ordering, limits, exact pairs, removal, migration and account isolation")
    }
}
