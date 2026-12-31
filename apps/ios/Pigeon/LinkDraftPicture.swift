import ImageIO
import UIKit

/// A page's picture, read only after the person asked for this preview. Rust owns all HTTP requests.
enum LinkDraftPicture {
    @MainActor static func load(_ url: String, model: Model, thread: String) async throws -> LinkDraft.Thumbnail? {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("link-draft-" + UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        _ = try await model.ask("link_picture", ["url": url, "to": file.path], in: thread, slow: true)
        try Task.checkCancellation()
        return await Task.detached(priority: .utility) { make(file) }.value
    }

    private static func make(_ file: URL) -> LinkDraft.Thumbnail? {
        guard let size = (try? file.resourceValues(forKeys: [.fileSizeKey]))?.fileSize, size > 0, size <= 8 * 1_024 * 1_024,
              let source = CGImageSourceCreateWithURL(file as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int, let height = properties[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0, width <= 32_768, height <= 32_768 else { return nil }
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
                                      kCGImageSourceCreateThumbnailWithTransform: true,
                                      kCGImageSourceShouldCacheImmediately: true,
                                      kCGImageSourceThumbnailMaxPixelSize: LinkDraft.thumbnailEdge]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        let bounds = CGRect(x: 0, y: 0, width: CGFloat(image.width), height: CGFloat(image.height))
        let drawn = UIGraphicsImageRenderer(size: bounds.size, format: format).image { context in
            UIColor.white.setFill()
            context.fill(bounds)
            UIImage(cgImage: image).draw(in: bounds)
        }
        guard let jpeg = drawn.jpegData(compressionQuality: 0.8) else { return nil }
        let small = LinkDraft.Thumbnail(jpeg: jpeg, width: image.width, height: image.height)
        return small.valid ? small : nil
    }
}
