import AVKit
import SwiftUI

/// The photos and videos of a chat, whole and one after another.
struct Viewer: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    @Environment(\.dismiss) private var dismiss
    let start: Message
    @ObservedObject var chat: Conversation
    /// A shared gallery, newest first; nil for those of the open chat.
    var among: [Message]?
    var reply: ((Message) -> Void)?
    var showInChat: ((Message) -> Void)?
    @State private var now = ""
    @State private var bare = false
    @State private var forwarding: Message?
    @State private var pulled = CGSize.zero

    private var all: [Message] {
        PhotoRuns.gallery(among ?? chat.rows, start: start, listed: among != nil,
                          firstUnread: chat.lines.first(where: \.unread)?.id)
    }

    var body: some View {
        let shown = all.first { $0.id == now } ?? start
        ZStack {
            Color.black.opacity(1 - min(0.6, abs(pulled.height) / 500)).ignoresSafeArea()
            TabView(selection: $now) {
                ForEach(all) { message in Shown(message: message, active: message.id == now) { withAnimation { bare.toggle() } }.tag(message.id) }
            }
            .tabViewStyle(.page(indexDisplayMode: .never)).ignoresSafeArea()
            .offset(y: pulled.height)
            .simultaneousGesture(DragGesture(minimumDistance: 20).onChanged { drag in
                if abs(drag.translation.height) > abs(drag.translation.width) * 1.5 { pulled = drag.translation }
            }.onEnded { drag in
                if abs(drag.translation.height) > 130, abs(drag.translation.height) > abs(drag.translation.width) * 1.5 { dismiss() } else { withAnimation { pulled = .zero } }
            })
            if !bare {
                VStack {
                    HStack {
                        Button { dismiss() } label: { Image(systemName: "xmark").frame(width: 44, height: 44) }.accessibilityLabel("Close")
                        VStack(alignment: .leading, spacing: 0) {
                            Text(shown.own ? "You" : shown.senderName ?? chat.message(shown.id)?.senderName ?? "Messenger user").font(.subheadline.bold())
                                .accessibilityIdentifier("viewer-current-" + shown.id)
                            Text(Words.divider(shown.at)).font(.caption)
                        }
                        Spacer()
                        if let showInChat {
                            Button { showInChat(shown); dismiss() } label: {
                                Image(systemName: "bubble.left").frame(width: 44, height: 44)
                            }.accessibilityLabel("Show in chat")
                        }
                    }
                    Spacer()
                    if !shown.body.isEmpty { Text(shown.body).font(.subheadline).padding(12).background(.black.opacity(0.5), in: RoundedRectangle(cornerRadius: 12)).padding(.horizontal) }
                    HStack {
                        button("Save", "square.and.arrow.down") { Task { await Saving.save(shown, media) } }
                        button("Copy", "doc.on.doc") { Task { await Saving.clip(shown, media) } }
                        button("Share", "square.and.arrow.up") { Task { if let file = await media.file(shown) { Saving.share([file]) } } }
                        if model.sendingAllowed {
                            button("Forward", "arrowshape.turn.up.right") { forwarding = shown }
                            if let reply, chat.canReply { button("Reply", "arrowshape.turn.up.left") { reply(shown); dismiss() } }
                        }
                    }
                    .padding(.vertical, 4).background(.black.opacity(0.35))
                }
                .foregroundStyle(.white)
            }
        }
        .statusBarHidden(bare).onAppear { if now.isEmpty { now = start.id } }
        .sheet(item: $forwarding) { Forward(message: $0, files: []) }
        .preferredColorScheme(.dark)
    }

    private func button(_ name: String, _ icon: String, _ act: @escaping () -> Void) -> some View {
        Button(action: act) { VStack(spacing: 3) { Image(systemName: icon).font(.title3); Text(name).font(.caption2) }.frame(maxWidth: .infinity, minHeight: 48) }
    }

    private struct Shown: View {
        @EnvironmentObject private var media: Media
        let message: Message, active: Bool
        let tap: () -> Void
        @State private var image: UIImage?
        @State private var detailFile: ZoomDetail.Source?
        @State private var player: AVPlayer?
        @State private var failed = false
        @State private var stream: VideoStream?
        @State private var whole = false
        @State private var retry = 0
        @State private var retryingFile = false
        @State private var observation: NSKeyValueObservation?
        @State private var loading = false
        @EnvironmentObject private var model: Model

        private func stop() {
            observation = nil
            player?.pause()
            player = nil
            stream?.close()
            stream = nil
        }

        var body: some View {
            ZStack {
                if let player { VideoPlayer(player: player) }
                else {
                    if let image = image ?? media.cached(message, sharp: true) ?? media.cached(message) {
                        Zoom(image: image, file: detailFile, active: active, tap: tap)
                    }
                    if failed || loading { wait }
                }
            }
            .task(id: "\(active)-\(whole)-\(model.hidden)-\(model.accountGeneration)-\(retry)") {
                stop()
                detailFile = nil
                let generation = model.accountGeneration
                guard active, !model.hidden, model.media === media else { return }
                loading = true
                failed = false
                defer { if !Task.isCancelled { loading = false } }
                if image == nil, let preview = await media.still(message, automatic: false), !Task.isCancelled { image = preview }
                guard !Task.isCancelled, !model.hidden else { return }
                #if DEMO
                if model.demo && message.kind != .video { return }
                #endif
                let reload = retryingFile
                retryingFile = false
                if !whole, let source = await VideoStream.open(message, media: media) {
                    guard !Task.isCancelled, !model.hidden else { source.close(); return }
                    try? AVAudioSession.sharedInstance().setCategory(.playback)
                    stream = source
                    player = source.player { whole = true }
                    player?.play()
                    return
                }
                guard !Task.isCancelled, !model.hidden else { return }
                let local = await media.file(message, quiet: true, reload: reload)
                guard !Task.isCancelled, !model.hidden else { return }
                guard let file = local else { failed = true; return }
                if message.kind == .video || (message.kind == .gif && !["gif", "webp"].contains(file.pathExtension)) {
                    try? AVAudioSession.sharedInstance().setCategory(.playback)
                    let item = AVPlayerItem(url: file)
                    observation = item.observe(\.status, options: [.new]) { item, _ in
                        guard item.status == .failed else { return }
                        Task { @MainActor in
                            guard player?.currentItem === item else { return }
                            stop()
                            failed = true
                        }
                    }
                    player = AVPlayer(playerItem: item)
                    player?.play()
                } else {
                    var decoded: UIImage?
                    if ["gif", "webp"].contains(file.pathExtension) { decoded = await Pictures.moving(file, edge: 1000) }
                    if decoded == nil { decoded = await Pictures.load(file, edge: 4000) }
                    guard !Task.isCancelled, !model.hidden else { return }
                    if let decoded {
                        image = decoded
                        if message.kind == .image || message.kind == .camera {
                            detailFile = ZoomDetail.Source(file: file, generation: generation)
                        }
                    } else { failed = true }
                }
            }
            .onDisappear { detailFile = nil; stop() }
        }

        @ViewBuilder private var wait: some View {
            if failed {
                Button {
                    failed = false
                    whole = false
                    retryingFile = true
                    retry += 1
                } label: { Label("Retry", systemImage: "arrow.clockwise").padding().background(.black.opacity(0.7), in: Capsule()) }
                .foregroundStyle(.white).accessibilityHint("Couldn’t load this media. Download it again.")
            }
            else if let part = media.progress[Media.key(message)] { ProgressView(value: part).tint(.white).frame(width: 160) }
            else { ProgressView().tint(.white) }
        }
    }
}

/// A picture that can be pulled larger.
struct Zoom: UIViewRepresentable {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    @Environment(\.scenePhase) private var scene
    let image: UIImage
    var file: ZoomDetail.Source? = nil
    var active = true
    let tap: () -> Void

    final class Scroller: UIScrollView, UIScrollViewDelegate {
        let picture = UIImageView()
        var tap: () -> Void = {}
        var privacy: ZoomDetailPrivacy?
        private var base: UIImage?
        private var source: ZoomDetail.Source?
        private var allowed: () -> Bool = { false }
        private var enabled = false, detailed = false, refused = false
        private var job: ZoomDetailJob?
        private var settle: Task<Void, Never>?

        override init(frame: CGRect) {
            super.init(frame: frame)
            delegate = self
            maximumZoomScale = 6
            showsVerticalScrollIndicator = false
            showsHorizontalScrollIndicator = false
            contentInsetAdjustmentBehavior = .never
            picture.contentMode = .scaleAspectFit
            addSubview(picture)
            let twice = UITapGestureRecognizer(target: self, action: #selector(doubled))
            twice.numberOfTapsRequired = 2
            addGestureRecognizer(twice)
            let once = UITapGestureRecognizer(target: self, action: #selector(tapped))
            once.require(toFail: twice)
            addGestureRecognizer(once)
            for name in [UIApplication.willResignActiveNotification, UIApplication.protectedDataWillBecomeUnavailableNotification] {
                NotificationCenter.default.addObserver(self, selector: #selector(suspend), name: name, object: nil)
            }
            NotificationCenter.default.addObserver(self, selector: #selector(memoryWarning), name: UIApplication.didReceiveMemoryWarningNotification, object: nil)
        }

        required init?(coder: NSCoder) { nil }
        deinit {
            settle?.cancel()
            job?.cancel()
            NotificationCenter.default.removeObserver(self)
        }

        func configure(_ image: UIImage, source: ZoomDetail.Source?, enabled: Bool, allowed: @escaping () -> Bool) {
            self.allowed = allowed
            if base !== image || self.source != source {
                releaseDetail()
                refused = false
                if let old = self.source, old != source { setZoomScale(1, animated: false) }
                base = image
                self.source = source
                picture.image = image
            }
            self.enabled = enabled
            if !enabled || !allowed() { releaseDetail() } else { schedule() }
        }

        func close() {
            enabled = false
            releaseDetail()
            privacy = nil
            allowed = { false }
            tap = {}
            base = nil
            source = nil
            picture.image = nil
            NotificationCenter.default.removeObserver(self)
        }

        @objc func suspend() { enabled = false; releaseDetail() }
        @objc private func memoryWarning() { releaseDetail(); refused = true }

        private func cancelRequest() {
            settle?.cancel()
            settle = nil
            job?.cancel()
            job = nil
        }

        private func releaseDetail() {
            cancelRequest()
            if detailed { picture.image = base }
            detailed = false
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window == nil { releaseDetail() } else { schedule() }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            // While it is whole, sideways and downward swipes belong to what is around it.
            isScrollEnabled = zoomScale > 1.01
            if zoomScale <= 1.01 { picture.frame = bounds; contentSize = bounds.size }
        }

        func viewForZooming(in scrollView: UIScrollView) -> UIView? { picture }
        func scrollViewWillBeginDragging(_ scrollView: UIScrollView) { cancelRequest() }
        func scrollViewWillBeginZooming(_ scrollView: UIScrollView, with view: UIView?) { cancelRequest() }
        func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) { if !decelerate { schedule() } }
        func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { schedule() }
        func scrollViewDidEndZooming(_ scrollView: UIScrollView, with view: UIView?, atScale scale: CGFloat) { schedule() }
        func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) { schedule() }
        func scrollViewDidZoom(_ scrollView: UIScrollView) {
            isScrollEnabled = zoomScale > 1.01
            if zoomScale <= 1.01 { releaseDetail() }
        }

        private func schedule() {
            guard enabled, allowed(), window != nil, !detailed, !refused, job == nil, source != nil,
                  base?.images == nil, let cg = base?.cgImage else { return }
            let fit = min(bounds.width / CGFloat(cg.width), bounds.height / CGFloat(cg.height))
            let displayed = Double(CGFloat(max(cg.width, cg.height)) * fit * zoomScale * (window?.screen.scale ?? 1))
            guard ZoomDetail.needed(base: max(cg.width, cg.height), displayed: displayed, zoom: Double(zoomScale)) else { return }
            settle?.cancel()
            settle = Task { [weak self] in
                do { try await Task.sleep(nanoseconds: 150_000_000) } catch { return }
                self?.sharpen()
            }
        }

        private func sharpen() {
            settle = nil
            guard enabled, allowed(), window != nil, zoomScale > 1.01, !isDragging, !isDecelerating, !isZooming,
                  !detailed, !refused, job == nil, let source, let cg = base?.cgImage else { return }
            let width = cg.width, height = cg.height
            job = ZoomDetailJob.start(decode: { job in
                ZoomDetailImageIO.read(source.file, baseWidth: width, baseHeight: height, job: job)
            }, receive: { [weak self] job, bitmap in
                guard let self, self.job === job, self.source == source, self.enabled, self.allowed(),
                      self.window != nil, self.zoomScale > 1.01 else { return }
                self.job = nil
                guard let bitmap else { self.refused = true; return }
                self.picture.image = UIImage(cgImage: bitmap.image)
                self.detailed = true
            })
        }

        @objc private func tapped() { tap() }

        @objc private func doubled(_ gesture: UITapGestureRecognizer) {
            if zoomScale > 1.01 { setZoomScale(1, animated: true); return }
            let point = gesture.location(in: picture), size = CGSize(width: bounds.width / 2.5, height: bounds.height / 2.5)
            zoom(to: CGRect(x: point.x - size.width / 2, y: point.y - size.height / 2, width: size.width, height: size.height), animated: true)
        }
    }

    func makeUIView(context: Context) -> Scroller {
        let view = Scroller()
        view.privacy = ZoomDetailPrivacy(model) { [weak view] in view?.suspend() }
        return view
    }

    func updateUIView(_ view: Scroller, context: Context) {
        view.tap = tap
        let model = model, media = media, generation = file?.generation ?? model.accountGeneration
        view.configure(image, source: file, enabled: active && scene == .active && !model.hidden && !model.accountBusy) { [weak model, weak media] in
            guard let model, let media else { return false }
            return !model.hidden && model.isCurrentAccount(generation) && model.media === media
                && UIApplication.shared.applicationState == .active && UIApplication.shared.isProtectedDataAvailable
        }
    }

    static func dismantleUIView(_ view: Scroller, coordinator: ()) { view.close() }
}
