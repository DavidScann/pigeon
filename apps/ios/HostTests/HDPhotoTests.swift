import Foundation

@main enum HDPhotoTests {
    private static func check(_ value: Bool, _ words: String) { precondition(value, words) }

    static func main() {
        dimensions()
        bounds()
        byteBudget()
        fallback()
        lifetime()
        print("HD photo: dimension/pixel bounds, JPEG byte budget, quality order, fallback and raster lifetime passed")
    }

    private static func dimensions() {
        for (width, height) in [(6000, 4000), (8064, 6048), (3000, 7000), (20_000, 1000)] {
            let plan = HDPhotoPreparation.plan(width: width, height: height, larger: true)
            check(plan[0].edge > 4096, "eligible large photos keep more detail than the old fixed edge")
            check(plan[0].qualities == [0.92, 0.85, 0.75], "expanded HD fits at good quality before falling back")
            check(plan[1].edge == 4096 && plan[1].qualities == [0.92, 0.77, 0.62, 0.47, 0.32], "the established HD settings are a fallback")
            check(plan == HDPhotoPreparation.plan(width: height, height: width, larger: true), "rotating or mirroring does not change the budget")
        }
        check(HDPhotoPreparation.plan(width: 640, height: 480, larger: true).map(\.edge) == [640], "small photos are never enlarged or retried at a larger size")
        check(HDPhotoPreparation.plan(width: 4032, height: 3024, larger: true).first?.edge == 4032, "ordinary twelve megapixel photos stay whole")
        check(HDPhotoPreparation.plan(width: 5000, height: 5000, larger: true).first?.edge == 4000, "large squares obey the area limit")
        check(HDPhotoPreparation.plan(width: 32_768, height: 512, larger: true).first?.edge == 8192, "panoramas still obey the edge limit")
        check(HDPhotoPreparation.plan(width: 6000, height: 4000, larger: false).map(\.edge) == [4096, 2048, 1024], "ineligible formats and multi-image sources use conservative fallbacks")
        for value in [Int.min, -1, 0, 32_769, Int.max] {
            for (width, height) in [(value, 4000), (4000, value)] {
                check(!HDPhotoPreparation.knownSize(width: width, height: height), "unreasonable source dimensions are not trusted")
                check(HDPhotoPreparation.plan(width: width, height: height, larger: true).first?.edge == 4000, "unknown bounds have a square-safe decode limit")
            }
        }
    }

    private static func bounds() {
        check(HDPhotoPreparation.fits(width: 4000, height: 4000, edge: 4000), "pixel boundary is inclusive")
        for (width, height, edge) in [(4001, 4000, 4096), (1, 8193, 8192), (1, 1, 8193),
                                      (0, 1, 1024), (1, 0, 1024), (-1, 1, 1024), (1, Int.max, 8192)] {
            check(!HDPhotoPreparation.fits(width: width, height: height, edge: edge), "invalid and unexpectedly large decodes are refused before drawing/encoding")
        }
        var state: UInt64 = 0x504947454f4e
        for _ in 0..<25_000 {
            state = state &* 6_364_136_223_846_793_005 &+ 1
            let width = Int(state % 32_768) + 1
            state = state &* 6_364_136_223_846_793_005 &+ 1
            let height = Int(state % 32_768) + 1
            let plan = HDPhotoPreparation.plan(width: width, height: height, larger: true)
            var previous = HDPhotoPreparation.mostEdge + 1
            for attempt in plan {
                let short = Int(ceil(Double(attempt.edge) * Double(min(width, height)) / Double(max(width, height))))
                check(attempt.edge < previous && attempt.edge <= max(width, height), "attempts strictly shrink and never upscale")
                check(HDPhotoPreparation.fits(width: attempt.edge, height: short, edge: attempt.edge), "even upward pixel rounding stays within the memory budget")
                previous = attempt.edge
            }
        }
    }

    private static func picture(_ edge: Int) -> HDPhotoPreparation.Picture<Int> {
        .init(image: edge, width: edge, height: max(1, edge * 2 / 3))
    }

    private static func byteBudget() {
        var encoded: [(Int, Double)] = []
        let boundary = Data(repeating: 1, count: HDPhotoPreparation.mostBytes)
        let made = HDPhotoPreparation.prepare(width: 6000, height: 4000, larger: true, decode: { picture($0) }, encode: { edge, quality in
            encoded.append((edge, quality))
            return boundary
        })
        check(made?.data.count == HDPhotoPreparation.mostBytes && encoded.count == 1, "the existing 8 MB limit is inclusive")
        check(encoded[0].1 == 0.92 && encoded[0].0 > 4096, "expanded HD begins at the original HD quality")
        for bad in [Data(), Data(repeating: 0, count: HDPhotoPreparation.mostBytes + 1)] {
            let failed = HDPhotoPreparation.prepare(width: 6000, height: 4000, larger: true, decode: { picture($0) }, encode: { _, _ in bad })
            check(failed == nil, "empty or oversized JPEG results can never be sent, even at the final fallback")
        }
    }

    private static func fallback() {
        var qualities: [Double] = []
        let tooBig = Data(repeating: 0, count: HDPhotoPreparation.mostBytes + 1)
        let made = HDPhotoPreparation.prepare(width: 6000, height: 4000, larger: true, decode: { picture($0) }, encode: { edge, quality in
            qualities.append(quality)
            return edge > 4096 ? tooBig : Data([1])
        })
        check(made?.picture.width == 4096 && qualities == [0.92, 0.85, 0.75, 0.92], "an expanded JPEG over budget falls back to established HD at its initial quality")
        var decoded: [Int] = []
        let smaller = HDPhotoPreparation.prepare(width: 6000, height: 4000, larger: true, decode: { edge in
            decoded.append(edge)
            return edge > 2048 ? nil : picture(edge)
        }, encode: { _, _ in Data([1]) })
        check(smaller?.picture.width == 2048 && decoded.count == 3, "decode failure retries at smaller bounded sizes")
        var encodes = 0
        let invalid = HDPhotoPreparation.prepare(width: 6000, height: 4000, larger: true, decode: { edge in
            edge > 4096 ? .init(image: edge, width: 4001, height: 4000) : picture(edge)
        }, encode: { _, _ in encodes += 1; return Data([1]) })
        check(invalid?.picture.width == 4096 && encodes == 1, "pixel-budget violations are rejected before encoding")
        let broken = HDPhotoPreparation.prepare(width: 80, height: 48, larger: true, decode: { picture($0) }, encode: { _, _ in nil })
        check(broken == nil, "encoder failure exhausts a finite fallback sequence")
        let absent: HDPhotoPreparation.Made<Int>? = HDPhotoPreparation.prepare(width: 0, height: 0, larger: true, decode: { _ in nil }, encode: { _, _ in Data([1]) })
        check(absent == nil, "no readable pixels means no output")
    }

    private final class Raster { let edge: Int; init(_ edge: Int) { self.edge = edge } }

    private static func lifetime() {
        weak var previous: Raster?
        let made = HDPhotoPreparation.prepare(width: 6000, height: 4000, larger: true, decode: { edge in
            check(previous == nil, "a failed raster is released before the next decode")
            let raster = Raster(edge)
            previous = raster
            return .init(image: raster, width: edge, height: edge * 2 / 3)
        }, encode: { raster, _ in raster.edge > 4096 ? nil : Data([1]) })
        check(made?.picture.width == 4096 && previous === made?.picture.image, "only the selected raster survives for the thumbnail")
    }
}
