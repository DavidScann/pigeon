import Foundation

/// Logical edges, matching SwiftUI's EdgeInsets. Geometry is always returned in physical
/// stage coordinates; leading/trailing are resolved exactly once for the current locale.
struct CallStageInsets: Equatable, Sendable {
    var top: CGFloat = 0
    var leading: CGFloat = 0
    var bottom: CGFloat = 0
    var trailing: CGFloat = 0
}

/// Camera-independent placement so rotation, drag limits and control avoidance can be
/// exercised with synthetic frames on the host, without ever opening a camera.
struct CallStageLayout: Equatable {
    enum Corner: CaseIterable, Equatable {
        case topLeading, topTrailing, bottomLeading, bottomTrailing

        var isTop: Bool { self == .topLeading || self == .topTrailing }
        var isLeading: Bool { self == .topLeading || self == .bottomLeading }

        func step(forward: Bool) -> Corner {
            let corners = Self.allCases
            let index = corners.firstIndex(of: self) ?? 0
            return corners[(index + (forward ? 1 : corners.count - 1)) % corners.count]
        }
    }

    let available: CGRect
    let previewSize: CGSize
    let rightToLeft: Bool

    /// A preview is omitted when controls leave too little space for a usable target.
    var canShowPreview: Bool { previewSize.width >= 44 && previewSize.height >= 44 }

    init(size: CGSize, safeArea: CallStageInsets = .init(), reserved: CallStageInsets = .init(),
         videoSize: CGSize? = nil, rightToLeft: Bool = false) {
        self.rightToLeft = rightToLeft
        let bounds = CGRect(origin: .zero, size: CGSize(width: Self.length(size.width), height: Self.length(size.height)))
        let safe = Self.inset(bounds, by: safeArea, rightToLeft: rightToLeft)
        let clear = Self.inset(safe, by: reserved, rightToLeft: rightToLeft)
        available = Self.inset(clear, by: CallStageInsets(top: 12, leading: 12, bottom: 12, trailing: 12),
                               rightToLeft: rightToLeft)

        let width = min(available.width, min(180, max(104, available.width * 0.28)))
        let height = min(available.height, min(200, max(104, available.height * 0.30)))
        let aspect: CGFloat
        if let videoSize, videoSize.width.isFinite, videoSize.height.isFinite,
           videoSize.width > 0, videoSize.height > 0,
           (videoSize.width / videoSize.height).isFinite, videoSize.width / videoSize.height > 0 {
            aspect = videoSize.width / videoSize.height
        } else { aspect = 3.0 / 4.0 }

        if width > 0, height > 0 {
            if aspect >= width / height { previewSize = CGSize(width: width, height: width / aspect) }
            else { previewSize = CGSize(width: height * aspect, height: height) }
        } else { previewSize = .zero }
    }

    func center(at corner: Corner, translation: CGSize = .zero) -> CGPoint {
        let left = corner.isLeading != rightToLeft
        let x = left ? available.minX + previewSize.width / 2 : available.maxX - previewSize.width / 2
        let y = corner.isTop ? available.minY + previewSize.height / 2 : available.maxY - previewSize.height / 2
        return clamped(CGPoint(x: x + Self.offset(translation.width), y: y + Self.offset(translation.height)))
    }

    func frame(at corner: Corner, translation: CGSize = .zero) -> CGRect {
        let center = center(at: corner, translation: translation)
        return CGRect(x: center.x - previewSize.width / 2, y: center.y - previewSize.height / 2,
                      width: previewSize.width, height: previewSize.height)
    }

    /// Release snaps to the closest of the same four positions exposed to VoiceOver.
    /// Ties retain the current edge, so a tap or a drag along one edge never switches sides.
    func corner(nearest point: CGPoint, keeping preferred: Corner) -> Corner {
        let point = clamped(point)
        let top = point.y == available.midY ? preferred.isTop : point.y < available.midY
        let leading = point.x == available.midX ? preferred.isLeading : (point.x < available.midX) != rightToLeft
        if top { return leading ? .topLeading : .topTrailing }
        return leading ? .bottomLeading : .bottomTrailing
    }

    func positionName(at corner: Corner) -> String {
        let left = corner.isLeading != rightToLeft
        switch (corner.isTop, left) {
        case (true, true): return "Top left"
        case (true, false): return "Top right"
        case (false, true): return "Bottom left"
        case (false, false): return "Bottom right"
        }
    }

    private func clamped(_ point: CGPoint) -> CGPoint {
        CGPoint(x: min(available.maxX - previewSize.width / 2,
                       max(available.minX + previewSize.width / 2, Self.offset(point.x))),
                y: min(available.maxY - previewSize.height / 2,
                       max(available.minY + previewSize.height / 2, Self.offset(point.y))))
    }

    private static func inset(_ rect: CGRect, by insets: CallStageInsets, rightToLeft: Bool) -> CGRect {
        let left = min(rect.width, length(rightToLeft ? insets.trailing : insets.leading))
        let right = min(rect.width - left, length(rightToLeft ? insets.leading : insets.trailing))
        let top = min(rect.height, length(insets.top))
        let bottom = min(rect.height - top, length(insets.bottom))
        return CGRect(x: rect.minX + left, y: rect.minY + top,
                      width: rect.width - left - right, height: rect.height - top - bottom)
    }

    private static func length(_ value: CGFloat) -> CGFloat { value.isFinite ? max(0, value) : 0 }
    private static func offset(_ value: CGFloat) -> CGFloat { value.isFinite ? value : 0 }
}
