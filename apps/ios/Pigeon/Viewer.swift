import AVKit
import SwiftUI

/// The photos and videos of a chat, whole and one after another.
struct Viewer: View {
    @EnvironmentObject private var media: Media
    @Environment(\.dismiss) private var dismiss
    let start: Message
    @ObservedObject var chat: Conversation
    /// A shared gallery, newest first; nil for those of the open chat.
    var among: [Message]?
    let reply: (Message) -> Void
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
                    }
                    Spacer()
                    if !shown.body.isEmpty { Text(shown.body).font(.subheadline).padding(12).background(.black.opacity(0.5), in: RoundedRectangle(cornerRadius: 12)).padding(.horizontal) }
                    HStack {
                        button("Save", "square.and.arrow.down") { Task { await Saving.save(shown, media) } }
                        button("Copy", "doc.on.doc") { Task { await Saving.clip(shown, media) } }
                        button("Share", "square.and.arrow.up") { Task { if let file = await media.file(shown) { Saving.share([file]) } } }
                        button("Forward", "arrowshape.turn.up.right") { forwarding = shown }
                        if among == nil { button("Reply", "arrowshape.turn.up.left") { dismiss(); reply(shown) } }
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
        @State private var player: AVPlayer?
        @State private var failed = false
        @State private var stream: VideoStream?
        @State private var whole = false
        @EnvironmentObject private var model: Model

        private func stop() {
            player?.pause()
            if stream != nil { player = nil; stream?.close(); stream = nil }
        }

        var body: some View {
            ZStack {
                if let player { VideoPlayer(player: player) }
                else if let image = image ?? media.cached(message, sharp: true) ?? media.cached(message) {
                    Zoom(image: image, tap: tap)
                    if message.kind == .video || message.kind == .gif { wait }
                } else { wait }
            }
            .task(id: "\(active)-\(whole)-\(model.hidden)-\(model.accountGeneration)") {
                stop()
                guard active, !model.hidden else { return }
                failed = false
                if image == nil { image = await media.still(message) }
                guard !Task.isCancelled else { return }
                if !whole, let source = await VideoStream.open(message, media: media) {
                    guard !Task.isCancelled else { source.close(); return }
                    try? AVAudioSession.sharedInstance().setCategory(.playback)
                    stream = source
                    player = source.player { whole = true }
                    player?.play()
                    return
                }
                guard !Task.isCancelled else { return }
                guard let file = await media.file(message) else { failed = true; return }
                guard !Task.isCancelled else { return }
                if message.kind == .video || message.kind == .gif {
                    try? AVAudioSession.sharedInstance().setCategory(.playback)
                    if player == nil { player = AVPlayer(url: file) }
                    player?.play()
                } else {
                    if file.pathExtension == "gif" { image = await Pictures.moving(file, edge: 1000) }
                    if let large = await Pictures.load(file, edge: 4000), image?.images == nil { image = large }
                }
            }
            .onDisappear { stop() }
        }

        @ViewBuilder private var wait: some View {
            if failed { Text("Couldn’t load this.").foregroundStyle(.white).padding().background(.black.opacity(0.5), in: Capsule()) }
            else if let part = media.progress[Media.key(message)] { ProgressView(value: part).tint(.white).frame(width: 160) }
            else { ProgressView().tint(.white) }
        }
    }
}

/// A picture that can be pulled larger.
struct Zoom: UIViewRepresentable {
    let image: UIImage
    let tap: () -> Void

    final class Scroller: UIScrollView, UIScrollViewDelegate {
        let picture = UIImageView()
        var tap: () -> Void = {}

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
        }

        required init?(coder: NSCoder) { nil }

        override func layoutSubviews() {
            super.layoutSubviews()
            // While it is whole, sideways and downward swipes belong to what is around it.
            isScrollEnabled = zoomScale > 1.01
            if zoomScale <= 1.01 { picture.frame = bounds; contentSize = bounds.size }
        }

        func viewForZooming(in scrollView: UIScrollView) -> UIView? { picture }
        @objc private func tapped() { tap() }

        @objc private func doubled(_ gesture: UITapGestureRecognizer) {
            if zoomScale > 1.01 { setZoomScale(1, animated: true); return }
            let point = gesture.location(in: picture), size = CGSize(width: bounds.width / 2.5, height: bounds.height / 2.5)
            zoom(to: CGRect(x: point.x - size.width / 2, y: point.y - size.height / 2, width: size.width, height: size.height), animated: true)
        }
    }

    func makeUIView(context: Context) -> Scroller { Scroller() }

    func updateUIView(_ view: Scroller, context: Context) {
        view.tap = tap
        if view.picture.image !== image { view.picture.image = image }
    }
}
