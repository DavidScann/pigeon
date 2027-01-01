import AVKit
import SwiftUI

@MainActor struct StoryViewer: View {
    @EnvironmentObject private var model: Model
    @ObservedObject private var callMedia = CallMedia.shared
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scene
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("stories") private var enabled = false
    @ObservedObject var feed: StoryFeed
    @StateObject private var playback = StoryPlayback()
    @State private var cursor: StoryCursor?
    @State private var clock = StoryClock()
    @State private var progress = 0.0
    @State private var pulled = 0.0
    @State private var held = false
    @State private var resting = false
    @State private var deleting = false
    @State private var busy = false
    @State private var retrying = false
    @State private var noticed = false
    @State private var loadedStory: String?
    @State private var reply = ""
    @State private var thread: String?
    @State private var account: String?
    @State private var session: Int?
    @State private var lastTick = Date()
    let changed: () -> Void
    @FocusState private var writing: Bool
    private let ticks = Timer.publish(every: 0.05, on: .main, in: .common).autoconnect()

    init(presentation: StoryPresentation, feed: StoryFeed, changed: @escaping () -> Void) {
        self.feed = feed
        self.changed = changed
        _cursor = State(initialValue: StoryCursor(people: presentation.people, start: presentation.start))
    }

    private var paused: Bool { resting || held || writing || !reply.isEmpty || deleting || busy || scene != .active || model.hidden || !enabled || callMedia.blocked && cursor?.shown.kind == .video }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let cursor {
                VStack(spacing: 8) {
                    header(cursor)
                    media(cursor).offset(y: pulled)
                }
                .padding(.top, 8)
                .safeAreaInset(edge: .bottom, spacing: 0) { footer(cursor) }
            } else { Button { dismiss() } label: { Text("Close").frame(minWidth: 44, minHeight: 44) } }
        }
        .foregroundStyle(.white).preferredColorScheme(.dark)
        .statusBarHidden().interactiveDismissDisabled(busy)
        .task(id: "\(cursor?.shown.id ?? "")/\(cursor?.shown.kind == .video ? callMedia.generation : 0)") {
            await load(preserveContext: loadedStory == cursor?.shown.id)
        }
        .onReceive(ticks) { tick($0) }
        .onReceive(NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime)) { notice in
            if let item = notice.object as? AVPlayerItem, item === playback.player?.currentItem, !paused { move(1) }
        }
        .onChange(of: paused) { playback.pause($0) }
        .onChange(of: enabled) { if !$0 { dismiss() } }
        .onChange(of: model.account) { if $0 != account { dismiss() } }
        .onChange(of: model.session) { if $0 != session { dismiss() } }
        .onChange(of: model.hidden) { if $0 { dismiss() } }
        .onChange(of: model.online) { _ in if model.session != session { dismiss() } }
        .onAppear { account = model.account; session = model.session; model.player.stop() }
        .onDisappear { playback.close() }
        .alert(cursor?.shown.kind == .video ? "Delete video?" : "Delete photo?", isPresented: $deleting) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) { Task { await remove() } }
        } message: { Text("Delete this from your story on Facebook and Messenger?") }
    }

    private func media(_ cursor: StoryCursor) -> some View {
        GeometryReader { area in
            ZStack {
                if let player = playback.player { StoryVideoSurface(player: player) }
                else if let image = playback.image { Image(uiImage: image).resizable().scaledToFit().accessibilityLabel("Story photo") }
                if callMedia.blocked && cursor.shown.kind == .video {
                    Label("Video paused during call", systemImage: "phone.fill")
                        .padding(16).background(.black.opacity(0.7), in: RoundedRectangle(cornerRadius: 16))
                } else if !playback.ready && !playback.failed {
                    ProgressView("Loading story…").tint(.white).accessibilityIdentifier("story.viewer.loading")
                }
                StoryTouchSurface(tapped: { previous in
                    if writing { writing = false } else { move(previous ? -1 : 1) }
                }, held: { held = $0 }, pulled: { pulled = $0 }, swiped: { direction in
                    withAnimation { pulled = 0 }
                    if let direction { if direction != 0 { move(direction) } } else { dismiss() }
                })
                .accessibilityLabel("Story by \(cursor.who.name)")
                .accessibilityHint("Tap left for the previous story or right for the next. Hold to pause. Swipe down to close.")
                .accessibilityAction(named: Text("Previous story")) { move(-1) }
                .accessibilityAction(named: Text("Next story")) { move(1) }
                .accessibilityAction(named: Text(paused ? "Play" : "Pause")) { resting.toggle() }
                if playback.failed {
                    VStack(spacing: 12) {
                        Label("Couldn’t load story", systemImage: "exclamationmark.circle")
                            .accessibilityIdentifier("story.viewer.problem")
                        Button { retry() } label: { Text("Try again").frame(minHeight: 44) }.buttonStyle(.bordered)
                            .disabled(retrying || !model.storyEnvironment.readable).accessibilityIdentifier("story.viewer.retry")
                    }.multilineTextAlignment(.center).padding(20)
                }
            }.frame(width: area.size.width, height: area.size.height)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func header(_ cursor: StoryCursor) -> some View {
        VStack(spacing: 6) {
            HStack(spacing: 3) {
                ForEach(cursor.who.stories.indices, id: \.self) { index in
                    GeometryReader { area in
                        Capsule().fill(.white.opacity(0.35)).overlay(alignment: .leading) {
                            Capsule().fill(.white).frame(width: area.size.width * (index < cursor.card ? 1 : index == cursor.card ? progress : 0))
                        }
                    }
                    .frame(height: 3)
                }
            }
            .accessibilityElement(children: .ignore).accessibilityLabel("Story \(cursor.card + 1) of \(cursor.who.stories.count)")
            PigeonLine {
                HStack(spacing: 10) {
                    StoryAvatar(person: cursor.who, files: playback.files)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(cursor.who.own ? "Your story" : cursor.who.name).font(.headline).lineLimit(2)
                        Text(Words.when(cursor.shown.at)).font(.subheadline).foregroundStyle(.white.opacity(0.8))
                    }
                    .fixedSize(horizontal: false, vertical: true)
                }.frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 0) {
                    Button { resting.toggle() } label: {
                        Image(systemName: resting ? "play.fill" : "pause.fill").frame(minWidth: 44, minHeight: 44)
                    }.accessibilityLabel(resting ? "Play story" : "Pause story")
                    if cursor.who.own {
                        Button { deleting = true } label: { Image(systemName: "trash").frame(minWidth: 44, minHeight: 44) }
                            .accessibilityLabel("Delete from your story").disabled(busy || !model.online)
                    }
                    Button { dismiss() } label: { Image(systemName: "xmark").frame(minWidth: 44, minHeight: 44) }
                        .accessibilityLabel("Close stories").accessibilityIdentifier("story.viewer.close")
                }.font(.body.weight(.semibold)).frame(maxWidth: typeSize.isAccessibilitySize ? .infinity : nil, alignment: .trailing)
            }
        }
        .padding(.horizontal, 12).padding(.bottom, 4).buttonStyle(.plain)
    }

    @ViewBuilder private func footer(_ cursor: StoryCursor) -> some View {
        if !cursor.who.own {
            VStack(spacing: 8) {
                if cursor.shown.answer {
                    if !writing {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 8) {
                                ForEach(StoryRules.reactions, id: \.self) { emoji in
                                    Button { Task { await react(emoji) } } label: {
                                        Text(emoji).font(.title).frame(minWidth: 44, minHeight: 44)
                                    }.accessibilityLabel("React \(emoji)")
                                }
                            }
                        }
                        .disabled(busy || !model.online || !playback.ready)
                    }
                    if thread != nil {
                        HStack(spacing: 10) {
                            TextField("Reply to \(cursor.who.name)…", text: $reply, axis: .vertical)
                                .lineLimit(1...3).font(.body).textFieldStyle(.plain).padding(12)
                                .background(.white.opacity(0.13), in: RoundedRectangle(cornerRadius: 22)).focused($writing)
                            Button { writing = false; Task { await answer() } } label: { Image(systemName: "paperplane.fill").font(.title3).frame(minWidth: 44, minHeight: 44) }
                                .accessibilityLabel("Send story reply")
                                .disabled(busy || !model.online || !StoryRules.validReply(reply))
                        }
                    }
                }
                if !cursor.shown.answer || thread == nil {
                    Button { Task { await message(cursor.who) } } label: { Text("Open chat").frame(maxWidth: .infinity, minHeight: 44) }
                        .buttonStyle(.bordered).disabled(busy)
                }
                if busy { ProgressView().tint(.white) }
            }
            .padding(.horizontal, 14).padding(.vertical, 8).frame(maxWidth: 560).frame(maxWidth: .infinity)
            .background(.black).buttonStyle(.plain)
        }
    }

    private func load(preserveContext: Bool = false) async {
        guard let cursor else { return }
        let origin = model.storyEnvironment
        guard origin.readable else { return }
        let card = cursor.shown
        clock = StoryClock(); progress = 0; lastTick = Date()
        // A call may interrupt and reload only the video. Keep the draft and receipt decision.
        if !preserveContext { noticed = false; reply = ""; thread = nil; writing = false; held = false }
        loadedStory = card.id
        await playback.load(card, model: model)
        guard !Task.isCancelled, origin.accepts(model.storyEnvironment), self.cursor?.shown.id == card.id else { return }
        playback.pause(paused)
        if !cursor.who.own {
            let found = (try? await model.ask("chat_with", ["person": cursor.who.id]))?.words("thread")
            if !Task.isCancelled, origin.accepts(model.storyEnvironment), self.cursor?.shown.id == card.id { thread = found }
        }
    }

    private func retry() {
        guard !retrying else { return }
        retrying = true
        Task { await load(preserveContext: true); retrying = false }
    }

    private func tick(_ now: Date) {
        let delta = min(0.2, max(0, now.timeIntervalSince(lastTick)))
        lastTick = now
        guard let cursor, !paused else { return }
        if let player = playback.player {
            if player.currentItem?.status == .failed { playback.fail(); return }
            let seconds = player.currentTime().seconds
            if seconds.isFinite, seconds > 0, player.currentItem?.status == .readyToPlay { playback.started() }
            if let duration = player.currentItem?.duration.seconds, duration.isFinite, duration > 0, seconds.isFinite {
                progress = min(1, max(0, seconds / duration))
                if progress >= 1 { move(1); return }
            }
        } else {
            clock.tick(delta, ready: playback.ready, paused: paused)
            progress = clock.progress
            if clock.finished { move(1); return }
        }
        if playback.ready && !noticed {
            noticed = true
            Task { await feed.viewed(cursor.shown, own: cursor.who.own, model: model) }
        }
    }

    private func move(_ direction: Int) {
        guard !busy, !deleting, var next = cursor else { return }
        writing = false; held = false; playback.pause(true)
        if next.move(direction) {
            if next == cursor { Task { await load() } }
            else { cursor = next }
        } else { dismiss() }
    }

    private func react(_ emoji: String) async {
        guard !busy, model.online, enabled, model.account == account, model.session == session, let cursor, !cursor.who.own, cursor.shown.answer else { return }
        busy = true
        defer { busy = false }
        let origin = model.storyEnvironment
        let result = await model.storyChange(.react(story: cursor.shown.id, emoji: emoji), from: origin)
        guard origin.accepts(model.storyEnvironment) else { return }
        Toast.say(result == .done ? "Reaction sent" : result == .refused ? "Couldn’t send your reaction" : "Couldn’t confirm your reaction was sent. It won’t be sent again automatically.")
    }

    private func answer() async {
        let text = reply.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !busy, StoryRules.validReply(text), model.online, enabled, model.account == account, model.session == session, let cursor, let thread, !cursor.who.own, cursor.shown.answer else { return }
        let origin = model.storyEnvironment
        busy = true; reply = ""; writing = false
        defer { busy = false }
        let card = cursor.shown
        let thumbnail = await StoryPhotoMaker.reply(playback.image)
        defer { if let thumbnail { try? FileManager.default.removeItem(at: thumbnail.file) } }
        let result = await model.storyChange(.reply(story: card.id, thread: thread, text: text, picture: thumbnail?.file.path, width: thumbnail?.width, height: thumbnail?.height), from: origin)
        guard origin.accepts(model.storyEnvironment) else { return }
        if result.restoreDraft, self.cursor?.shown.id == card.id, reply.isEmpty { reply = text }
        Toast.say(result == .done ? "Reply sent" : result == .refused ? "Couldn’t send your reply" : "Couldn’t confirm your reply was sent. It won’t be sent again automatically.")
    }

    private func remove() async {
        guard !busy, enabled, model.online, model.account == account, model.session == session, let cursor, cursor.who.own else { return }
        busy = true
        defer { busy = false }
        let origin = model.storyEnvironment
        let result = await model.storyChange(.delete(story: cursor.shown.id), from: origin)
        guard origin.accepts(model.storyEnvironment) else { return }
        Toast.say(result == .done ? "Deleted from your story" : result == .refused ? "Couldn’t delete this story" : "Couldn’t confirm this story was deleted. It won’t be sent again automatically.")
        if result != .refused { changed(); dismiss() }
    }

    private func message(_ who: StoryPerson) async {
        guard !busy, model.account == account, model.session == session else { return }
        let origin = model.storyEnvironment
        busy = true
        defer { busy = false }
        var route = thread
        if route == nil { route = (try? await model.ask("chat_with", ["person": who.id]))?.words("thread") }
        guard !Task.isCancelled, origin.accepts(model.storyEnvironment) else { return }
        let spot = if let route { await model.spot(route) } else { nil as Spot? }
        guard !Task.isCancelled, origin.accepts(model.storyEnvironment) else { return }
        dismiss()
        if let spot { model.show(spot) }
        else { model.path.append(.person(who.id, who.name)) }
    }
}

@MainActor private final class StoryPlayback: ObservableObject {
    @Published private(set) var image: UIImage?
    @Published private(set) var player: AVPlayer?
    @Published private(set) var ready = false
    @Published private(set) var failed = false
    let files = StoryFiles()
    private var turn = UUID()
    private let playback = CallMediaPlayback()

    func load(_ card: StoryCard, model: Model) async {
        if failed { files.discard(card) }
        playback.stop(); player = nil; image = nil; ready = false; failed = false
        turn = UUID()
        let mine = turn
        let audioTicket = CallMedia.shared.generation
        if card.kind == .video {
            async let clip = files.media(card, model: model)
            if let still = await files.media(card, model: model, still: true), let preview = await Pictures.load(still, edge: 1600), turn == mine, !Task.isCancelled { image = preview }
            guard let file = await clip, turn == mine, !Task.isCancelled else { if turn == mine && !Task.isCancelled { failed = true }; return }
            guard CallMedia.shared.permits(audioTicket) else { return }
            let next = AVPlayer(url: file)
            guard playback.prepare(next, ticket: audioTicket) else { return }
            player = next
        } else {
            guard let file = await files.media(card, model: model), let photo = await Pictures.load(file, edge: 3000), turn == mine, !Task.isCancelled else {
                if turn == mine && !Task.isCancelled { failed = true }; return
            }
            image = photo; ready = true
        }
    }

    func pause(_ paused: Bool) { if paused { player?.pause() } else { playback.play() } }
    func started() { if !ready { ready = true } }
    func fail() { player?.pause(); ready = false; failed = true }
    func close() { turn = UUID(); playback.stop(); player = nil; image = nil; files.close() }
}

private struct StoryVideoSurface: UIViewRepresentable {
    let player: AVPlayer
    final class Surface: UIView { override class var layerClass: AnyClass { AVPlayerLayer.self } }
    func makeUIView(context: Context) -> Surface { Surface() }
    func updateUIView(_ view: Surface, context: Context) {
        (view.layer as? AVPlayerLayer)?.player = player
        (view.layer as? AVPlayerLayer)?.videoGravity = .resizeAspect
    }
    static func dismantleUIView(_ view: Surface, coordinator: ()) { (view.layer as? AVPlayerLayer)?.player = nil }
}

/// Recognizers live over the media, leaving the reply field and viewer controls to SwiftUI.
private struct StoryTouchSurface: UIViewRepresentable {
    let tapped: (Bool) -> Void
    let held: (Bool) -> Void
    let pulled: (Double) -> Void
    /// Nil dismisses, +/-1 changes story, zero restores a short drag.
    let swiped: (Int?) -> Void

    final class Surface: UIView {
        var callbacks: StoryTouchSurface?
        override init(frame: CGRect) {
            super.init(frame: frame)
            let tap = UITapGestureRecognizer(target: self, action: #selector(tap(_:)))
            let hold = UILongPressGestureRecognizer(target: self, action: #selector(hold(_:)))
            hold.minimumPressDuration = 0.25
            let pan = UIPanGestureRecognizer(target: self, action: #selector(pan(_:)))
            pan.maximumNumberOfTouches = 1
            tap.require(toFail: hold); tap.require(toFail: pan)
            addGestureRecognizer(tap); addGestureRecognizer(hold); addGestureRecognizer(pan)
        }
        required init?(coder: NSCoder) { nil }
        @objc private func tap(_ gesture: UITapGestureRecognizer) { callbacks?.tapped(gesture.location(in: self).x < bounds.width / 3) }
        @objc private func hold(_ gesture: UILongPressGestureRecognizer) { callbacks?.held(gesture.state == .began || gesture.state == .changed) }
        @objc private func pan(_ gesture: UIPanGestureRecognizer) {
            let delta = gesture.translation(in: self)
            let vertical = abs(delta.y) > abs(delta.x) * 1.5
            switch gesture.state {
            case .began, .changed: callbacks?.held(true); callbacks?.pulled(vertical ? Double(delta.y) : 0)
            case .ended:
                callbacks?.held(false)
                if vertical && (abs(delta.y) > 130 || abs(delta.y) > 30 && abs(gesture.velocity(in: self).y) > 700) { callbacks?.swiped(nil) }
                else if !vertical && abs(delta.x) > 60 { callbacks?.swiped(delta.x < 0 ? 1 : -1) }
                else { callbacks?.swiped(0) }
            case .cancelled, .failed: callbacks?.held(false); callbacks?.swiped(0)
            default: break
            }
        }
    }
    func makeUIView(context: Context) -> Surface { Surface() }
    func updateUIView(_ view: Surface, context: Context) { view.callbacks = self }
}
