import Foundation

// Synthetic sizes and gesture values only. This links the production geometry helper,
// without SwiftUI, a camera, a call, the Rust library or any Apple SDK.
@main struct CallStageTests {
    static func main() {
        let checks = CallStageChecks()
        safeAreaAndControls(checks)
        aspectAndRotation(checks)
        draggingAndAccessibility(checks)
        rtl(checks)
        smallAndInvalidStages(checks)
        layoutMatrix(checks)
        print("CallStage: \(checks.count) checks passed")
    }

    private static let portrait = CGSize(width: 544, height: 960)
    private static let landscape = CGSize(width: 1280, height: 720)
    private static let phone = CGSize(width: 393, height: 852)

    private static func safeAreaAndControls(_ checks: CallStageChecks) {
        let safe = CallStageInsets(top: 59, bottom: 34)
        let reserved = CallStageInsets(top: 96, leading: 6, bottom: 192, trailing: 8)
        let stage = CallStageLayout(size: phone, safeArea: safe, reserved: reserved, videoSize: portrait)
        checks.check(stage.available == CGRect(x: 18, y: 167, width: 355, height: 447), "safe area + controls + margin added once")
        checks.check(stage.canShowPreview, "normal portrait preview available")
        for corner in CallStageLayout.Corner.allCases {
            let frame = stage.frame(at: corner)
            contained(frame, in: stage.available, checks, "safe corner \(corner)")
            checks.check(frame.minY >= 59 + 96 + 12, "preview below header")
            checks.check(frame.maxY <= phone.height - 34 - 192 - 12, "preview above controls/home indicator")
        }
        let outside = CallStageLayout(size: CGSize(width: 393, height: 500), videoSize: portrait)
        checks.check(outside.available == CGRect(x: 12, y: 12, width: 369, height: 476), "stage already outside controls needs no reservation")
        let enlarged = CallStageLayout(size: phone, safeArea: safe,
                                      reserved: CallStageInsets(top: 150, bottom: 300), videoSize: portrait)
        for corner in CallStageLayout.Corner.allCases {
            contained(enlarged.frame(at: corner, translation: CGSize(width: 100_000, height: 100_000)),
                      in: enlarged.available, checks, "controls grow during drag")
        }
    }

    private static func aspectAndRotation(_ checks: CallStageChecks) {
        let portraitStage = CallStageLayout(size: phone, safeArea: CallStageInsets(top: 59, bottom: 34),
                                           reserved: CallStageInsets(top: 96, bottom: 192), videoSize: portrait)
        let landscapeStage = CallStageLayout(size: CGSize(width: 852, height: 393),
                                            safeArea: CallStageInsets(leading: 59, bottom: 21, trailing: 59),
                                            reserved: CallStageInsets(top: 60, bottom: 108), videoSize: landscape)
        checks.check(portraitStage.previewSize.height > portraitStage.previewSize.width, "portrait capture stays portrait")
        checks.check(landscapeStage.previewSize.width > landscapeStage.previewSize.height, "rotated capture stays landscape")
        checks.near(portraitStage.previewSize.width / portraitStage.previewSize.height, portrait.width / portrait.height, "portrait ratio preserved")
        checks.near(landscapeStage.previewSize.width / landscapeStage.previewSize.height, landscape.width / landscape.height, "landscape ratio preserved")
        for corner in CallStageLayout.Corner.allCases {
            for stage in [portraitStage, landscapeStage] {
                let center = stage.center(at: corner)
                checks.check(stage.corner(nearest: center, keeping: corner) == corner, "semantic corner survives rotation")
                contained(stage.frame(at: corner), in: stage.available, checks, "rotation stays safe")
                contained(stage.frame(at: corner, translation: CGSize(width: -900, height: 900)),
                          in: stage.available, checks, "rotation while dragging stays safe")
            }
        }
        let square = CallStageLayout(size: phone, videoSize: CGSize(width: 512, height: 512))
        checks.near(square.previewSize.width, square.previewSize.height, "square camera frame stays square")
        let tablet = CallStageLayout(size: CGSize(width: 1024, height: 1366), videoSize: portrait)
        checks.check(tablet.previewSize.height > portraitStage.previewSize.height, "preview adapts to larger stage")
        checks.check(tablet.previewSize.width <= 180 && tablet.previewSize.height <= 200, "large-screen preview remains bounded")
    }

    private static func draggingAndAccessibility(_ checks: CallStageChecks) {
        let stage = CallStageLayout(size: phone, safeArea: CallStageInsets(top: 59, bottom: 34),
                                   reserved: CallStageInsets(top: 100, bottom: 180), videoSize: portrait)
        let displacements = [CGSize.zero, CGSize(width: 34, height: 56), CGSize(width: -100_000, height: -100_000),
                             CGSize(width: 100_000, height: 100_000), CGSize(width: -100_000, height: 100_000),
                             CGSize(width: 100_000, height: -100_000)]
        for corner in CallStageLayout.Corner.allCases {
            for displacement in displacements {
                contained(stage.frame(at: corner, translation: displacement), in: stage.available, checks, "drag clamps continuously")
            }
            checks.check(stage.corner(nearest: CGPoint(x: stage.available.midX, y: stage.available.midY), keeping: corner) == corner,
                         "center tie keeps chosen semantic edges")
        }
        let across = stage.center(at: .topTrailing, translation: CGSize(width: -100_000, height: 100_000))
        checks.check(stage.corner(nearest: across, keeping: .topTrailing) == .bottomLeading, "drag across stage changes both edges")
        let atBottom = stage.frame(at: .bottomLeading)
        let dragged = stage.frame(at: .topTrailing, translation: CGSize(width: -100_000, height: 100_000))
        checks.check(atBottom == dragged, "drag and explicit corner action share the same final position")

        var forward = CallStageLayout.Corner.topLeading
        var backward = CallStageLayout.Corner.topLeading
        var visited = [CallStageLayout.Corner]()
        for _ in 0..<4 {
            visited.append(forward)
            forward = forward.step(forward: true)
            backward = backward.step(forward: false)
        }
        checks.check(forward == .topLeading && backward == .topLeading, "VoiceOver adjustment wraps in both directions")
        checks.check(CallStageLayout.Corner.allCases.allSatisfy { visited.contains($0) }, "VoiceOver adjustment reaches every drag destination")
        checks.check(stage.positionName(at: .topLeading) == "Top left" && stage.positionName(at: .bottomTrailing) == "Bottom right",
                     "spoken position describes the physical destination")
    }

    private static func rtl(_ checks: CallStageChecks) {
        let safe = CallStageInsets(top: 20, leading: 59, bottom: 21, trailing: 8)
        let reserved = CallStageInsets(top: 62, leading: 80, bottom: 94, trailing: 12)
        let size = CGSize(width: 852, height: 393)
        let ltr = CallStageLayout(size: size, safeArea: safe, reserved: reserved, videoSize: landscape)
        let rtl = CallStageLayout(size: size, safeArea: safe, reserved: reserved, videoSize: landscape, rightToLeft: true)
        checks.check(ltr.previewSize == rtl.previewSize, "RTL does not change camera aspect or scale")
        checks.near(ltr.available.minX, size.width - rtl.available.maxX, "asymmetric safe area/control strips mirror once")
        for corner in CallStageLayout.Corner.allCases {
            let left = ltr.frame(at: corner), right = rtl.frame(at: corner)
            checks.near(left.minX, size.width - right.maxX, "semantic corner mirrors exactly once")
            checks.near(left.minY, right.minY, "RTL preserves vertical edge")
            checks.check(rtl.corner(nearest: rtl.center(at: corner), keeping: corner) == corner, "RTL release restores semantic corner")
            contained(right, in: rtl.available, checks, "RTL preview avoids asymmetric controls")
        }
        checks.check(rtl.positionName(at: .topLeading) == "Top right" && rtl.positionName(at: .bottomTrailing) == "Bottom left",
                     "RTL VoiceOver actions name the same physical corners as dragging")
        checks.check(rtl.corner(nearest: CGPoint(x: -10_000, y: 10_000), keeping: .topLeading) == .bottomTrailing,
                     "RTL physical lower-left drag selects logical bottom trailing")
    }

    private static func smallAndInvalidStages(_ checks: CallStageChecks) {
        for size in [CGSize.zero, CGSize(width: 40, height: 60), CGSize(width: -10, height: -20),
                     CGSize(width: CGFloat.nan, height: CGFloat.infinity)] {
            let stage = CallStageLayout(size: size, videoSize: portrait)
            checks.check(!stage.canShowPreview, "unusable/invalid stage omits local preview")
            finite(stage.available, checks, "invalid stage has finite geometry")
            finite(stage.frame(at: .bottomTrailing), checks, "hidden preview has finite geometry")
        }
        let blocked = CallStageLayout(size: phone, reserved: CallStageInsets(top: 700, bottom: 300), videoSize: portrait)
        checks.check(!blocked.canShowPreview, "overfull controls hide preview instead of covering actions")
        let narrow = CallStageLayout(size: phone, reserved: CallStageInsets(leading: 360), videoSize: portrait)
        checks.check(!narrow.canShowPreview, "no usable horizontal target hides preview")
        let thinFrame = CallStageLayout(size: phone, videoSize: CGSize(width: 4096, height: 1))
        checks.check(!thinFrame.canShowPreview, "extreme source aspect cannot create a tiny inaccessible drag target")
        for invalid in [CGSize.zero, CGSize(width: -20, height: 100), CGSize(width: CGFloat.infinity, height: 10)] {
            let stage = CallStageLayout(size: phone, videoSize: invalid)
            checks.near(stage.previewSize.width / stage.previewSize.height, 0.75, "invalid camera dimensions use a stable fallback")
        }
    }

    private static func layoutMatrix(_ checks: CallStageChecks) {
        let sizes = [CGSize(width: 320, height: 568), CGSize(width: 375, height: 667), phone,
                     CGSize(width: 430, height: 932), CGSize(width: 568, height: 320),
                     CGSize(width: 852, height: 393), CGSize(width: 1024, height: 768), CGSize(width: 768, height: 1024)]
        let videos = [portrait, landscape, CGSize(width: 640, height: 480), CGSize(width: 480, height: 640),
                      CGSize(width: 1080, height: 1920), CGSize(width: 1920, height: 1080), CGSize(width: 512, height: 512)]
        let reservations = [CallStageInsets(), CallStageInsets(top: 90, bottom: 170),
                            CallStageInsets(top: 160, leading: 60, bottom: 240, trailing: 10),
                            CallStageInsets(top: 400, bottom: 600)]
        var seed: UInt64 = 0x415350454354
        for size in sizes {
            let safe = size.width > size.height ? CallStageInsets(leading: 59, bottom: 21, trailing: 17) : CallStageInsets(top: 59, bottom: 34)
            for video in videos {
                for reserved in reservations {
                    for rtl in [false, true] {
                        let stage = CallStageLayout(size: size, safeArea: safe, reserved: reserved, videoSize: video, rightToLeft: rtl)
                        finite(stage.available, checks, "matrix finite available rectangle")
                        if !stage.canShowPreview { continue }
                        checks.near(stage.previewSize.width / stage.previewSize.height, video.width / video.height, "matrix preserves frame aspect")
                        for corner in CallStageLayout.Corner.allCases {
                            for _ in 0..<12 {
                                seed = seed &* 6364136223846793005 &+ 1
                                let x = CGFloat(Int(seed >> 32) % 8_000 - 4_000)
                                seed = seed &* 6364136223846793005 &+ 1
                                let y = CGFloat(Int(seed >> 32) % 8_000 - 4_000)
                                let frame = stage.frame(at: corner, translation: CGSize(width: x, height: y))
                                finite(frame, checks, "matrix finite drag rectangle")
                                contained(frame, in: stage.available, checks, "matrix safe/control-constrained drag")
                                let chosen = stage.corner(nearest: CGPoint(x: frame.midX, y: frame.midY), keeping: corner)
                                contained(stage.frame(at: chosen), in: stage.available, checks, "matrix safe snap destination")
                            }
                        }
                    }
                }
            }
        }
    }

    private static func finite(_ rect: CGRect, _ checks: CallStageChecks, _ title: String) {
        checks.check(rect.origin.x.isFinite && rect.origin.y.isFinite && rect.size.width.isFinite && rect.size.height.isFinite &&
                     rect.width >= 0 && rect.height >= 0, title)
    }

    private static func contained(_ rect: CGRect, in outer: CGRect, _ checks: CallStageChecks, _ title: String) {
        let tolerance: CGFloat = 0.000_001
        checks.check(rect.minX >= outer.minX - tolerance && rect.maxX <= outer.maxX + tolerance &&
                     rect.minY >= outer.minY - tolerance && rect.maxY <= outer.maxY + tolerance, title)
    }
}

private final class CallStageChecks {
    private(set) var count = 0

    func check(_ value: Bool, _ title: String) {
        count += 1
        if !value { fatalError("FAILED: \(title)") }
    }

    func near(_ actual: CGFloat, _ expected: CGFloat, _ title: String) {
        check(abs(actual - expected) < 0.000_001, "\(title): \(actual) vs \(expected)")
    }
}
