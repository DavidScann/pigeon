import Foundation

/// Android PhotoGridRow's square cards: two or three step aside, four or more form a pile.
struct PhotoLayout {
    static let spread = 3, pile = 4
    static let edge = 160.0
    struct Card: Equatable {
        let index: Int
        let x, y, angle: Double
    }
    let stacked: Bool
    let cards: [Card]
    let width, height: Double

    init(count: Int, own: Bool) {
        let stacked = count > Self.spread
        self.stacked = stacked
        width = count <= 0 ? 0 : Self.edge + (stacked ? 34 : count > 1 ? 56 : 0)
        height = count <= 0 ? 0 : Self.edge + (stacked ? 44 : Double(count - 1) * 140)
        let lies = [(0.0, 0.0, 0.0), (-11, -4, -4), (12, -12, 4), (3, -16, -4)]
        cards = (0..<min(max(0, count), Self.pile)).map { index in
            if stacked {
                let lie = lies[index]
                return Card(index: index, x: 17 + lie.0, y: 22 + lie.1, angle: lie.2)
            }
            let aside = (count - 1 - index) % 2 == 1
            return Card(index: index, x: count > 1 && own != aside ? 56 : 0, y: Double(index) * 140, angle: 0)
        }
    }
}
