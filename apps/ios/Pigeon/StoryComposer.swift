import ImageIO
import PhotosUI
import SwiftUI

/// Picking is local; sharing is available only after the real audience has loaded and is visible.
@MainActor struct StoryComposer: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("stories") private var enabled = false
    @State private var picked: PhotosPickerItem?
    @State private var photo: StoryPhotoMaker.Photo?
    @State private var audience: StoryAudience?
    @State private var audienceLoading = false
    @State private var preparing = false
    @State private var sharing = false
    @State private var problem = ""
    @State private var account: String?
    @State private var session: Int?
    let refresh: () -> Void

    private var mayShare: Bool { enabled && !model.hidden && model.online && audience != nil && photo != nil && !preparing && !sharing && model.account == account && model.session == session }

    var body: some View {
        NavigationStack {
            GeometryReader { area in
                ScrollView {
                    let sideBySide = area.size.width >= 640 && !typeSize.isAccessibilitySize
                    let layout = sideBySide ? AnyLayout(HStackLayout(alignment: .top, spacing: 20)) : AnyLayout(VStackLayout(spacing: 16))
                    layout {
                        preview(height: photo == nil ? 160 : min(420, max(180, area.size.height * 0.58)))
                        options
                    }
                    .padding(20).frame(maxWidth: sideBySide ? 840 : 560).frame(maxWidth: .infinity)
                }
            }
            .background(Color(.systemGroupedBackground))
            .safeAreaInset(edge: .bottom, spacing: 0) {
                Button { Task { await share() } } label: {
                    Group { if sharing { ProgressView("Sharing…") } else { Text("Share").bold() } }
                        .frame(maxWidth: .infinity, minHeight: 44)
                }
                .buttonStyle(.borderedProminent).disabled(!mayShare)
                .frame(maxWidth: 520).padding(.horizontal, 20).padding(.vertical, 12)
                .frame(maxWidth: .infinity).background(.bar)
            }
            .navigationTitle("Add to story").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(sharing) } }
        }
        .interactiveDismissDisabled(sharing)
        .onAppear { account = model.account; session = model.session }
        .task(id: model.online && scene == .active) { if model.online && scene == .active { await readAudience() } }
        .task(id: picked) { await prepare() }
        .onChange(of: enabled) { if !$0 { dismiss() } }
        .onChange(of: model.account) { _ in dismiss() }
        .onChange(of: model.hidden) { if $0 { dismiss() } }
        .onDisappear { photo?.remove() }
    }

    private func preview(height: CGFloat) -> some View {
        ZStack {
            if let photo {
                Color.black
                Image(uiImage: photo.image).resizable().scaledToFit().padding(8).accessibilityLabel("Your story photo preview")
            } else {
                Color(.secondarySystemGroupedBackground)
                VStack(spacing: 10) {
                    Image(systemName: "photo").font(.largeTitle).foregroundStyle(Color.pigeon).accessibilityHidden(true)
                    Text("Add a photo to your story").font(.headline)
                    Text("Review it here before sharing.").font(.subheadline).foregroundStyle(.secondary)
                }.multilineTextAlignment(.center).padding(16)
            }
            if preparing {
                ProgressView("Preparing photo…").padding(16).background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
            }
        }
        .frame(maxWidth: .infinity).frame(height: photo == nil ? nil : height).frame(minHeight: 160)
        .clipShape(RoundedRectangle(cornerRadius: 16))
    }

    private var options: some View {
        let photoAction = photo == nil ? "Choose photo" : "Change photo"
        return VStack(alignment: .leading, spacing: 16) {
            PhotosPicker(selection: $picked, matching: .images, photoLibrary: .shared()) {
                Label(photoAction, systemImage: "photo")
                    .frame(maxWidth: .infinity, minHeight: 44)
            }
            .buttonStyle(.bordered).disabled(sharing || preparing)
            VStack(alignment: .leading, spacing: 10) {
                if let audience {
                    Label {
                        Text("Who can see your story: \(audience.name)").font(.headline)
                    } icon: { Image(systemName: "person.2").foregroundStyle(Color.pigeon) }
                    if !audience.about.isEmpty { Text(audience.about).font(.subheadline).foregroundStyle(.secondary) }
                    Text("Visible for 24 hours on Facebook and Messenger.").font(.subheadline).foregroundStyle(.secondary)
                    Text("Change your audience in Facebook or Messenger, then reload it here.").font(.footnote).foregroundStyle(.secondary)
                } else if audienceLoading { ProgressView("Loading story audience…") }
                else if problem.isEmpty { Text("Load your audience before sharing.").font(.subheadline).foregroundStyle(.secondary) }
                Divider()
                Button { Task { await readAudience() } } label: {
                    Label("Reload audience", systemImage: "arrow.clockwise").frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                }
                .disabled(sharing || audienceLoading || !model.online)
            }
            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading).padding(16)
            .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16))
            if !problem.isEmpty {
                Label(problem, systemImage: "exclamationmark.circle").font(.subheadline).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }.frame(maxWidth: .infinity, alignment: .leading)
    }

    private func readAudience() async {
        guard !audienceLoading, !sharing, enabled, model.online, !model.hidden else { return }
        let owner = model.account, connection = model.session
        audience = nil; audienceLoading = true
        defer { audienceLoading = false }
        let result = try? await model.ask("story_audience", slow: true)
        guard !Task.isCancelled, enabled, model.account == owner, model.session == connection else { return }
        audience = result.flatMap(StoryAudience.init)
        if audience != nil { account = owner; session = connection }
        if audience == nil { problem = "Couldn’t load who can see your story. Nothing has been shared." }
        else { problem = "" }
    }

    private func prepare() async {
        guard let picked else { return }
        preparing = true; problem = ""
        defer { preparing = false }
        guard let original = try? await picked.loadTransferable(type: Picked.self) else {
            if !Task.isCancelled { problem = "This photo couldn’t be opened. Choose a readable picture up to 8 MB." }; return
        }
        defer { try? FileManager.default.removeItem(at: original.url.deletingLastPathComponent()) }
        guard !Task.isCancelled else { return }
        let made = await StoryPhotoMaker.page(original.url)
        guard !Task.isCancelled, enabled, model.account == account else { made?.remove(); return }
        guard let made else { problem = "Choose a readable picture up to 8 MB. Nothing has been shared."; return }
        photo?.remove(); photo = made
    }

    private func share() async {
        guard mayShare, let photo else { return }
        sharing = true
        defer { sharing = false }
        let result = await model.storyChange(.photo(path: photo.file.path), from: model.storyEnvironment)
        guard model.account == account, model.session == session else { return }
        if result == .refused { problem = "Couldn’t add to your story. Nothing was shared."; return }
        Toast.say(result == .done ? "Added to your story" : "Couldn’t confirm it was added to your story. It won’t be shared again automatically.")
        refresh(); dismiss()
    }
}

enum StoryPhotoMaker {
    struct Photo {
        let file: URL
        let image: UIImage
        var width: Int { image.cgImage?.width ?? 0 }
        var height: Int { image.cgImage?.height ?? 0 }
        func remove() { try? FileManager.default.removeItem(at: file) }
    }

    /// A new portrait JPEG strips all source metadata, including location.
    static func page(_ file: URL) async -> Photo? {
        await Task.detached(priority: .userInitiated) { () -> Photo? in
            guard let bytes = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize, (1...8_000_000).contains(bytes),
                  let image = Pictures.small(CGImageSourceCreateWithURL(file as CFURL, nil), 3840),
                  let fit = StoryPhotoLayout.fit(width: Double(image.size.width), height: Double(image.size.height)) else { return nil }
            let format = UIGraphicsImageRendererFormat()
            (format.scale, format.opaque) = (1, true)
            let canvas = CGSize(width: StoryPhotoLayout.width, height: StoryPhotoLayout.height)
            let shown = UIGraphicsImageRenderer(size: canvas, format: format).image { context in
                UIColor.black.setFill(); context.fill(CGRect(origin: .zero, size: canvas))
                image.draw(in: CGRect(x: fit.x, y: fit.y, width: fit.width, height: fit.height))
            }
            return write(shown, quality: 0.9)
        }.value
    }

    /// The optional small copy sent with an encrypted story reply, just as on Android.
    static func reply(_ image: UIImage?) async -> Photo? {
        guard let image else { return nil }
        return await Task.detached(priority: .userInitiated) { () -> Photo? in
            let scale = min(1, 480 / max(image.size.width, image.size.height))
            let size = CGSize(width: max(1, (image.size.width * scale).rounded()), height: max(1, (image.size.height * scale).rounded()))
            let format = UIGraphicsImageRendererFormat()
            (format.scale, format.opaque) = (1, true)
            let small = UIGraphicsImageRenderer(size: size, format: format).image { context in
                UIColor.white.setFill(); context.fill(CGRect(origin: .zero, size: size)); image.draw(in: CGRect(origin: .zero, size: size))
            }
            return write(small, quality: 0.8)
        }.value
    }

    private static func write(_ image: UIImage, quality: CGFloat) -> Photo? {
        guard let jpeg = image.jpegData(compressionQuality: quality), (1...8_000_000).contains(jpeg.count) else { return nil }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("pigeon-story-" + UUID().uuidString).appendingPathExtension("jpg")
        do { try jpeg.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]); return Photo(file: file, image: image) }
        catch { try? FileManager.default.removeItem(at: file); return nil }
    }
}
