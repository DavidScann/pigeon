import Foundation

/// HD keeps more of a large still, within the existing photo byte limit and a bounded raster.
/// Android PhotoQuality keeps its prepared original for HD and uses 2048 pixels for standard.
enum HDPhotoPreparation {
    static let mostBytes = 8_000_000
    // At most 64 MB for each RGB8 raster. Decode and redraw may coexist; retries release both.
    // This is below the old 4096-square worst case, including for large square inputs.
    static let mostPixels = 16_000_000
    static let mostEdge = 8192
    static let sourceEdge = 32_768
    static let legacyEdge = 4096

    struct Attempt: Equatable {
        let edge: Int
        let qualities: [Double]
    }

    struct Picture<Image> {
        let image: Image
        let width: Int, height: Int
    }

    struct Made<Image> {
        let picture: Picture<Image>
        let data: Data
    }

    static func knownSize(width: Int, height: Int) -> Bool {
        (1...sourceEdge).contains(width) && (1...sourceEdge).contains(height)
    }

    static func fits(width: Int, height: Int, edge: Int) -> Bool {
        width > 0 && height > 0 && edge > 0 && edge <= mostEdge
            && width <= edge && height <= edge && width <= mostPixels / height
    }

    static func plan(width: Int, height: Int, larger: Bool) -> [Attempt] {
        let known = knownSize(width: width, height: height)
        let ceiling = known && larger ? mostEdge : legacyEdge
        let first: Int
        if known {
            let long = max(width, height), ratio = Double(min(width, height)) / Double(long)
            var edge = min(ceiling, long, Int(sqrt(Double(mostPixels) / ratio)))
            // ImageIO can round the short side upward. Account for that before asking it to decode.
            while edge > 1 && Double(edge) * ceil(Double(edge) * ratio) > Double(mostPixels) { edge -= 1 }
            first = edge
        } else {
            // Missing, malformed or unreasonable bounds never trigger a full-size decode.
            first = min(ceiling, Int(sqrt(Double(mostPixels))))
        }
        var attempts: [Attempt] = []
        for ceiling in [first, legacyEdge, 2048, 1024] {
            let edge = min(first, ceiling)
            guard !attempts.contains(where: { $0.edge == edge }) else { continue }
            // An expanded raster must fit at good quality, or use the established smaller HD path.
            let qualities = edge > legacyEdge ? [0.92, 0.85, 0.75] : [0.92, 0.77, 0.62, 0.47, 0.32]
            attempts.append(Attempt(edge: edge, qualities: qualities))
        }
        return attempts
    }

    static func prepare<Image>(width: Int, height: Int, larger: Bool,
                               decode: (Int) -> Picture<Image>?, encode: (Image, Double) -> Data?) -> Made<Image>? {
        for attempt in plan(width: width, height: height, larger: larger) {
            func render() -> Made<Image>? {
                guard let picture = decode(attempt.edge),
                      fits(width: picture.width, height: picture.height, edge: attempt.edge) else { return nil }
                for quality in attempt.qualities {
                    guard let data = encode(picture.image, quality), !data.isEmpty, data.count <= mostBytes else { continue }
                    return Made(picture: picture, data: data)
                }
                return nil
            }
            #if canImport(ObjectiveC)
            let made = autoreleasepool(invoking: render)
            #else
            let made = render()
            #endif
            if let made { return made }
        }
        return nil
    }
}
