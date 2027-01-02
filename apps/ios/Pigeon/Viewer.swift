import AVKit
import SwiftUI

/// The photos and videos of a chat, whole and one after another.
struct Viewer: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var media: Media
    @EnvironmentObject private var outbox: Outbox
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let start: Message
    @ObservedObject var chat: Conversation
    /// A shared gallery, newest first; nil for those of the open chat.
    var among: [Message]?
    var reply: ((Message) -> Void)?
    var showInChat: ((Message) -> Void)?
    var allowsChatAction: ((Message) -> Bool)?
    var allowsMedia: ((Message) -> Bool)?
    var validateMedia: ((Message) async -> Message?)?
    private struct Check: Hashable {
        let id: String
        let generation, revision: Int
        let allowed: Bool
    }
    @State private var approved: Check?
    @State private var verified: Message?
    @State private var reacting: Message?
    @State private var visible = false
    @State private var now = ""
    @State private var bare = false
    @State private var forwarding: Message?
    @State private var pulled = CGSize.zero

    private var all: [Message] {
        PhotoRuns.gallery(among ?? chat.rows, start: start, listed: among != nil,
                          firstUnread: chat.lines.first(where: \.unread)?.id)
    }

    var body: some View {
        let pages = all
        let selected = now.isEmpty ? start.id : now
        let shown = pages.first { $0.id == selected } ?? start
        let check = Check(id: selected, generation: model.accountGeneration, revision: model.revision,
                          allowed: selected == shown.id && available(shown))
        let ready = check.allowed && (validateMedia == nil || approved == check)
        ZStack {
            Color.black.opacity(1 - min(0.6, abs(pulled.height) / 500)).ignoresSafeArea()
            TabView(selection: $now) {
                ForEach(pages) { message in
                    Group {
                        // Do not instantiate an unverified neighboring page, even from cache.
                        if validateMedia == nil || (approved?.id == message.id && message.id == selected) {
                            Shown(message: message, active: message.id == now) { withAnimation { bare.toggle() } }
                        } else { Color.black }
                    }.tag(message.id)
                }
            }
            .opacity(ready ? 1 : 0).allowsHitTesting(ready).accessibilityHidden(!ready)
            .tabViewStyle(.page(indexDisplayMode: .never)).ignoresSafeArea()
            .offset(y: pulled.height)
            .simultaneousGesture(DragGesture(minimumDistance: 20).onChanged { drag in
                if abs(drag.translation.height) > abs(drag.translation.width) * 1.5 { pulled = drag.translation }
            }.onEnded { drag in
                if abs(drag.translation.height) > 130, abs(drag.translation.height) > abs(drag.translation.width) * 1.5 { dismiss() } else { withAnimation { pulled = .zero } }
            })
            if !ready { ProgressView().tint(.white) }
            if !bare && ready { controls(validateMedia == nil ? shown : verified ?? shown, check) }
        }
        .statusBarHidden(bare).onAppear { visible = true; if now.isEmpty { now = start.id } }
        .onDisappear { visible = false }
        .task(id: check) {
            guard check.allowed else { forwarding = nil; dismiss(); return }
            guard let validateMedia else { return }
            let valid = await validateMedia(shown)
            guard !Task.isCancelled, model.revision == check.revision, model.isCurrentAccount(check.generation) else { return }
            guard let valid, valid.id == check.id, available(valid) else {
                approved = nil; forwarding = nil; reacting = nil; dismiss(); return
            }
            verified = valid
            approved = check
        }
        .sheet(item: $forwarding) { Forward(message: $0, files: []) }
        .sheet(item: $reacting) { message in
            EmojiSheet { react($0, to: message, check) }.presentationDetents([.height(140)])
        }
        .preferredColorScheme(.dark)
    }

    private func available(_ message: Message) -> Bool {
        guard !model.hidden, !model.accountBusy, model.media === media, message.thread == chat.spot.id,
              !message.unsent, !message.event, message.kind.pictured else { return false }
        if let allowsMedia { return allowsMedia(message) }
        guard let stored = chat.message(message.id) else { return false }
        return !stored.unsent && !stored.event && stored.kind == message.kind
    }

    private func controls(_ shown: Message, _ check: Check) -> some View {
        let mayOpen = allowsChatAction?(shown) != false
        return GeometryReader { space in
            VStack(spacing: 8) {
                chrome(height: max(44, space.size.height * 0.3), alignment: .top) {
                    header(shown, check, mayOpen: mayOpen)
                }
                Spacer(minLength: 8)
                chrome(height: max(48, space.size.height * 0.45), alignment: .bottom) {
                    VStack(spacing: 8) {
                        if !shown.body.isEmpty {
                            Text(shown.body).font(.subheadline).fixedSize(horizontal: false, vertical: true)
                                .padding(.horizontal, 12).padding(.vertical, 8)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(.black.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
                        }
                        Group {
                            if dynamicTypeSize.isAccessibilitySize {
                                VStack(spacing: 4) { actions(shown, check, mayOpen: mayOpen) }
                            } else { HStack(alignment: .top, spacing: 0) { actions(shown, check, mayOpen: mayOpen) } }
                        }
                        .padding(.vertical, 4).background(.black.opacity(0.35))
                    }
                    .padding(.horizontal, 8).frame(maxWidth: 760).frame(maxWidth: .infinity)
                }
            }
        }
        .foregroundStyle(.white)
    }

    // Keep ordinary chrome at its intrinsic height; only overflowing text and
    // controls scroll, leaving the full-size media and its gestures untouched.
    private func chrome<Chrome: View>(height: CGFloat, alignment: Alignment, @ViewBuilder content: () -> Chrome) -> some View {
        ViewThatFits(in: .vertical) {
            content().fixedSize(horizontal: false, vertical: true)
            ScrollView { content() }
        }
        .frame(maxHeight: height, alignment: alignment)
    }

    private func header(_ shown: Message, _ check: Check, mayOpen: Bool) -> some View {
        HStack(spacing: 4) {
            Button { dismiss() } label: { Image(systemName: "xmark").frame(width: 44, height: 44) }.accessibilityLabel("Close")
            VStack(alignment: .leading, spacing: 2) {
                Text(shown.own ? "You" : shown.senderName ?? chat.message(shown.id)?.senderName ?? "Messenger user").font(.subheadline.bold())
                    .accessibilityIdentifier("viewer-current-" + shown.id)
                if shown.at.timeIntervalSince1970 > 0 { Text(Words.divider(shown.at)).font(.caption) }
            }
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            if mayOpen && model.sendingAllowed && chat.canReply { reactionMenu(shown, check) }
            if let showInChat, mayOpen {
                Button { if current(shown, check), allowsChatAction?(shown) != false { showInChat(shown); dismiss() } } label: {
                    Image(systemName: "bubble.left").frame(width: 44, height: 44)
                }
                .accessibilityLabel("Show in chat")
            }
        }
        .padding(.horizontal, 4).padding(.vertical, 2).background(.black.opacity(0.35))
    }

    @ViewBuilder private func actions(_ shown: Message, _ check: Check, mayOpen: Bool) -> some View {
        button("Save", "square.and.arrow.down") { Task { if current(shown, check) { await Saving.save(shown, media, allowed: { current(shown, check) }) } } }
        button("Copy", "doc.on.doc") { Task { if current(shown, check) { await Saving.clip(shown, media, allowed: { current(shown, check) }) } } }
        button("Share", "square.and.arrow.up") { Task {
            if current(shown, check), let file = await media.file(shown), current(shown, check) { Saving.share([file]) }
        } }
        if model.sendingAllowed && mayOpen {
            button("Forward", "arrowshape.turn.up.right") { if current(shown, check) { forwarding = shown } }
            if let reply, chat.canReply {
                button("Reply", "arrowshape.turn.up.left") {
                    if current(shown, check), allowsChatAction?(shown) != false { reply(shown); dismiss() }
                }
            }
        }
    }

    private func reactionMenu(_ message: Message, _ check: Check) -> some View {
        let mine = outbox.mine(message)
        let choices = Emoji.quick + (mine.isEmpty || Emoji.quick.contains { Emoji.same($0, mine) } ? [] : [mine])
        return Menu {
            ForEach(choices, id: \.self) { emoji in
                Button(Emoji.same(emoji, mine) ? "Remove " + emoji : emoji) { react(emoji, to: message, check) }
            }
            Button("More reactions") { if current(message, check) { reacting = message } }
        } label: {
            Group {
                if mine.isEmpty { Image(systemName: "face.smiling") } else { Text(mine) }
            }.frame(width: 44, height: 44)
        }
        .accessibilityLabel("React").accessibilityValue(mine)
        .disabled(!outbox.canQueueAction(in: message.thread) || outbox.changing(message.id, in: message.thread))
    }

    private func react(_ emoji: String, to message: Message, _ check: Check) {
        guard current(message, check), allowsChatAction?(message) != false, chat.canReply, model.sendingAllowed else { return }
        Task {
            // The gallery can contain a lightweight row. Re-read the exact saved message
            // before toggling, so choosing the existing reaction removes it.
            guard let account = model.account, current(message, check),
                  let row = (try? await model.ask("from", ["message": message.id, "limit": 1], in: message.thread))?.rows("rows").first,
                  current(message, check), allowsChatAction?(message) != false, model.sendingAllowed, chat.canReply else { return }
            let fresh = Message(row, me: account)
            guard fresh.id == message.id, fresh.thread == message.thread, fresh.kind == message.kind,
                  !fresh.unsent, !fresh.event, fresh.kind.pictured else { return }
            outbox.react(emoji, to: fresh)
        }
    }

    private func current(_ message: Message, _ check: Check) -> Bool {
        visible && now == check.id && message.id == check.id && model.isCurrentAccount(check.generation) && available(message)
            && (validateMedia == nil || approved == check && model.revision == check.revision)
    }

    private func button(_ name: String, _ icon: String, _ act: @escaping () -> Void) -> some View {
        let layout = dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(HStackLayout(spacing: 8)) : AnyLayout(VStackLayout(spacing: 3))
        return Button(action: act) {
            layout {
                Image(systemName: icon).font(.title3)
                Text(name).font(dynamicTypeSize.isAccessibilitySize ? .body : .caption)
                    .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, minHeight: 48).contentShape(Rectangle())
        }
    }

    @MainActor
    private struct Shown: View {
        @EnvironmentObject private var media: Media
        @ObservedObject private var callMedia = CallMedia.shared
        let message: Message, active: Bool
        let tap: () -> Void
        @State private var image: UIImage?
        @State private var detailFile: ZoomDetail.Source?
        @State private var player: AVPlayer?
        @State private var playback = CallMediaPlayback()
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
            playback.stop()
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
                    if callMedia.blocked && (message.kind == .video || message.kind == .gif && image == nil) {
                        Label("Video paused during call", systemImage: "phone.fill")
                            .foregroundStyle(.white).padding().background(.black.opacity(0.7), in: Capsule())
                    } else if failed || loading { wait }
                }
            }
            .task(id: "\(active)-\(whole)-\(model.hidden)-\(model.accountGeneration)-\(retry)-\(message.kind == .video || message.kind == .gif ? callMedia.generation : 0)") {
                stop()
                detailFile = nil
                let generation = model.accountGeneration
                let audioTicket = callMedia.generation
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
                if message.kind == .video, !callMedia.permits(audioTicket) { return }
                if !whole, let source = await VideoStream.open(message, media: media) {
                    guard !Task.isCancelled, !model.hidden, callMedia.permits(audioTicket) else { source.close(); return }
                    let next = source.player { whole = true }
                    guard playback.prepare(next, ticket: audioTicket) else { source.close(); return }
                    stream = source
                    player = next
                    playback.play()
                    return
                }
                guard !Task.isCancelled, !model.hidden else { return }
                let local = await media.file(message, quiet: true, reload: reload)
                guard !Task.isCancelled, !model.hidden else { return }
                guard let file = local else { failed = true; return }
                if message.kind == .video || (message.kind == .gif && !["gif", "webp"].contains(file.pathExtension)) {
                    guard callMedia.permits(audioTicket) else { return }
                    let item = AVPlayerItem(url: file)
                    observation = item.observe(\.status, options: [.new]) { item, _ in
                        guard item.status == .failed else { return }
                        Task { @MainActor in
                            guard player?.currentItem === item else { return }
                            stop()
                            failed = true
                        }
                    }
                    let next = AVPlayer(playerItem: item)
                    guard playback.prepare(next, ticket: audioTicket) else { observation = nil; return }
                    player = next
                    playback.play()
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
            .onReceive(NotificationCenter.default.publisher(for: CallMedia.blockedNotification)) { _ in
                if player != nil || stream != nil { stop() }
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
            else {
                DownloadProgress(meter: media.meter(for: message)) { part in
                    if let part { ProgressView(value: part).tint(.white).frame(width: 160) }
                    else { ProgressView().tint(.white) }
                }
            }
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
