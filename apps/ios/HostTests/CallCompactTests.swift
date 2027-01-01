import Foundation

@main @MainActor struct CallCompactTests {
    private static var count = 0

    static func main() {
        portraitAndOverflow()
        landscapeAndRotation()
        safeAreaMatrix()
        invalidGeometry()
        print("CallCompact: \(count) checks passed")
    }

    private static func portraitAndOverflow() {
        for size in [CGSize(width: 320, height: 480), CGSize(width: 393, height: 724), CGSize(width: 768, height: 960)] {
            let normal = CallCompactLayout(size: size, headerHeight: 110, controlsHeight: 200)
            check(!normal.usesSidebar, "portrait retains header and bottom controls")
            check(normal.headerHeight == 110 && normal.controlsHeight == 200, "ordinary portrait panels keep their intrinsic heights")
            check(normal.reserved == CallStageInsets(top: 126, bottom: 216), "ordinary portrait uses the existing reservations")

            // Synthetic text measurements for long names, waiting/notice text,
            // a two-line route title, and large accessibility Dynamic Type.
            let large = CallCompactLayout(size: size, headerHeight: 520, controlsHeight: 1_200)
            check(large.headerHeight < 520 && large.controlsHeight < 1_200, "overflow content gets bounded scroll viewports")
            check(large.headerHeight + large.controlsHeight < large.contentHeight, "portrait panels cannot consume the stage")
            let stage = CallStageLayout(size: size, reserved: large.reserved, videoSize: CGSize(width: 1080, height: 1920))
            check(stage.canShowPreview, "portrait scrolling still leaves room for a portrait self preview")
            for corner in CallStageLayout.Corner.allCases {
                let frame = stage.frame(at: corner)
                check(frame.minY + 0.000_001 >= large.reserved.top + 12, "self preview clears the actual header viewport")
                check(frame.maxY <= size.height - large.reserved.bottom - 12 + 0.000_001, "self preview clears the actual controls viewport")
            }
        }
        let longTitle = CallCompactLayout(size: CGSize(width: 393, height: 724), headerHeight: 340, controlsHeight: 200)
        check(longTitle.headerHeight == 340 && longTitle.controlsHeight == 200, "a long portrait title keeps its full height when both panels fit")
    }

    private static func landscapeAndRotation() {
        let size = CGSize(width: 568, height: 267)
        let normal = CallCompactLayout(size: size, headerHeight: 110, controlsHeight: 200)
        let waiting = CallCompactLayout(size: size, headerHeight: 520, controlsHeight: 3_000)
        check(normal.usesSidebar && waiting.usesSidebar, "short landscape always uses the sidebar")
        check(normal.reserved == waiting.reserved, "waiting/notice and Dynamic Type growth do not hide the self preview")
        check(normal.reserved.top == 0 && normal.reserved.bottom == 0, "landscape does not retain stale portrait height reservations")
        check(normal.reserved.trailing == normal.sidebarWidth + CallCompactLayout.margin, "reservation matches the entire visible sidebar")
        let stage = CallStageLayout(size: size, reserved: normal.reserved, videoSize: CGSize(width: 1080, height: 1920))
        check(stage.canShowPreview, "short landscape has a usable self preview")
        let previous = CallStageLayout(size: size, reserved: CallStageInsets(top: 126, bottom: 216))
        check(!previous.canShowPreview, "regression fixture reproduces the stacked chrome failure")
        let portrait = CallCompactLayout(size: CGSize(width: 320, height: 480), headerHeight: 110, controlsHeight: 200)
        check(!portrait.usesSidebar && portrait.reserved.trailing == 0, "rotation back removes the sidebar reservation")
    }

    private static func safeAreaMatrix() {
        let phones: [(CGSize, CallStageInsets)] = [
            (CGSize(width: 568, height: 320), CallStageInsets(top: 32, bottom: 21)),
            (CGSize(width: 667, height: 375), CallStageInsets(top: 32, bottom: 21)),
            (CGSize(width: 812, height: 375), CallStageInsets(top: 32, leading: 44, bottom: 21, trailing: 44)),
            (CGSize(width: 844, height: 390), CallStageInsets(top: 32, leading: 47, bottom: 21, trailing: 47)),
            (CGSize(width: 896, height: 414), CallStageInsets(top: 32, leading: 44, bottom: 21, trailing: 20)),
            (CGSize(width: 1194, height: 834), CallStageInsets(top: 50, bottom: 20)),
        ]
        let videos = [CGSize(width: 1080, height: 1920), CGSize(width: 544, height: 960),
                      CGSize(width: 1920, height: 1080), CGSize(width: 640, height: 480), CGSize(width: 512, height: 512)]
        for (size, safe) in phones {
            let safeSize = CGSize(width: size.width - safe.leading - safe.trailing, height: size.height - safe.top - safe.bottom)
            for measured in [(CGFloat(110), CGFloat(200)), (160, 340), (520, 920), (1_600, 3_000)] {
                let layout = CallCompactLayout(size: safeSize, headerHeight: measured.0, controlsHeight: measured.1)
                check(layout.usesSidebar, "landscape fixture uses a sidebar")
                check(layout.sidebarWidth <= 320 && layout.sidebarWidth >= 220, "sidebar has a usable, bounded width")
                check(layout.contentHeight + 2 * CallCompactLayout.margin == safeSize.height, "scroll viewport fits between safe edges")
                for rtl in [false, true] {
                    let safeLeft = rtl ? safe.trailing : safe.leading
                    let panelX = rtl ? safeLeft + CallCompactLayout.margin : size.width - safe.trailing - CallCompactLayout.margin - layout.sidebarWidth
                    let panel = CGRect(x: panelX, y: safe.top + CallCompactLayout.margin,
                                       width: layout.sidebarWidth, height: layout.contentHeight)
                    for video in videos {
                        let stage = CallStageLayout(size: size, safeArea: safe, reserved: layout.reserved, videoSize: video, rightToLeft: rtl)
                        check(stage.canShowPreview, "self preview remains usable with landscape safe areas and any synthetic text height")
                        for corner in CallStageLayout.Corner.allCases {
                            for drag in [CGSize.zero, CGSize(width: 100_000, height: 100_000), CGSize(width: -100_000, height: -100_000)] {
                                let frame = stage.frame(at: corner, translation: drag)
                                check(!frame.intersects(panel), "dragged preview never overlaps the visible controls, including RTL")
                                check(frame.minY + 0.000_001 >= safe.top + 12 && frame.maxY <= size.height - safe.bottom - 12 + 0.000_001, "dragged preview stays inside vertical safe edges")
                                check(frame.minX + 0.000_001 >= safeLeft + 12 && frame.maxX <= safeLeft + safeSize.width - 12 + 0.000_001, "dragged preview stays inside horizontal safe edges")
                            }
                        }
                    }
                }
            }
        }
    }

    private static func invalidGeometry() {
        for size in [CGSize.zero, CGSize(width: 20, height: 10), CGSize(width: -10, height: -20),
                     CGSize(width: CGFloat.infinity, height: CGFloat.nan)] {
            let layout = CallCompactLayout(size: size, headerHeight: .infinity, controlsHeight: .nan)
            for value in [layout.sidebarWidth, layout.contentHeight, layout.headerHeight, layout.controlsHeight,
                          layout.reserved.top, layout.reserved.bottom, layout.reserved.trailing] {
                check(value.isFinite && value >= 0, "transient/invalid geometry never emits invalid frame lengths")
            }
        }
    }

    private static func check(_ value: Bool, _ message: String) {
        count += 1
        if !value { fatalError("FAILED: \(message)") }
    }
}
