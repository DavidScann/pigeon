import CoreLocation
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// What is being written in one chat.
@MainActor final class Draft: ObservableObject {
    @Published var text = ""
    @Published var mentions: [Keep.Mention] = []
    @Published private(set) var replying: Message?
    @Published private(set) var editing: Message?
    @Published var focused = false
    @Published var query: String?
    /// Files picked and not sent yet.
    @Published var picked: [URL] = []
    let hand = MessageBox.Hand()
    private var waitingReply: String?
    private var before: Keep.Draft?
    /// The message that was being answered before an edit began.
    private var answered: Message?
    private var composed = false

    var words: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    func reply(to message: Message) { stopEditing(); replying = message; focused = true }
    func stopReplying() { replying = nil }

    func edit(_ message: Message) {
        // From one edit to the next, what was written before the first one stays.
        if editing == nil {
            before = Keep.Draft(text: text, mentions: mentions, reply: replying?.id ?? waitingReply)
            answered = replying
        }
        (replying, editing, text, mentions, focused) = (nil, message, message.body, [], true)
    }

    func stopEditing() {
        guard editing != nil else { return }
        (editing, text, mentions, replying, before, answered) = (nil, before?.text ?? "", before?.mentions ?? [], answered, nil, nil)
    }

    func load(_ keep: Keep, _ thread: String) {
        guard text.isEmpty, let saved = keep.draft(thread) else { return }
        (text, mentions, waitingReply) = (saved.text, saved.mentions, saved.reply)
    }

    /// The message a kept draft answers, once the chat was read.
    func found(_ rows: [Message]) {
        guard editing == nil, let id = waitingReply, replying == nil, let message = rows.first(where: { $0.id == id }) else { return }
        (replying, waitingReply) = (message, nil)
    }

    func save(_ keep: Keep, _ thread: String) {
        let kept = editing == nil ? Keep.Draft(text: text, mentions: mentions, reply: replying?.id ?? waitingReply) : before ?? Keep.Draft()
        keep.setDraft(kept, thread)
    }

    func clear() { (text, mentions, replying, query, waitingReply) = ("", [], nil, nil, nil) }

    /// Tells the others that something is being typed, where that is on.
    func composing(_ on: Bool, _ model: Model, _ thread: String) {
        guard on || composed else { return }
        composed = on
        Task { _ = try? await model.ask("composing", ["active": on], in: thread) }
    }
}

/// How a held emoji swells: fast at first, then slower, until it pops.
enum Balloon {
    static let lasts = 5.0, most = 2.05

    static func swelled(_ past: Double) -> Double {
        let left = 1 - min(1, past / lasts)
        return 1 + (most - 1) * (1 - left * left)
    }

    /// The size it is sent in, 1 to 3.
    static func size(_ past: Double) -> Int { min(3, max(1, Int(((swelled(past) - 1) / 0.3).rounded()))) }

    /// Its small shake in degrees, stronger towards the pop.
    static func shake(_ past: Double) -> Double {
        let part = past / lasts
        return (0.5 + 2 * part * part) * sin(past * 2 * .pi / 0.13)
    }
}

/// The bar a message is written in.
struct Composer: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var outbox: Outbox
    @EnvironmentObject private var keep: Keep
    let spot: Spot
    @ObservedObject var chat: Conversation
    @ObservedObject var draft: Draft
    let look: Look
    @Binding var sheet: ChatSheet?
    let sent: () -> Void
    @StateObject private var recorder = Recorder()
    @StateObject private var finder = PlaceFinder()
    @State private var photos: [PhotosPickerItem] = []
    @State private var choosing = false
    @State private var camera = false
    @State private var files = false
    @State private var open = true
    /// Since when the quick emoji swells, and whether it popped under the finger.
    @State private var swelling: Date?
    @State private var popped = false
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var growing: Task<Void, Never>?
    @State private var asked: Question?

    private var sealed: Bool { chat.kind == 2 }

    var body: some View {
        VStack(spacing: 0) {
            if let info = chat.info, info.restricted { Text("You restricted \(info.who)").font(.caption).foregroundStyle(.secondary).padding(.top, 8) }
            if let query = draft.query, spot.group { People(query: query, members: chat.info?.members ?? [], me: model.account ?? "") { draft.hand.name($0, $1) } }
            above
            if recorder.recording { recording } else { bar }
        }
        .frame(maxWidth: 820).frame(maxWidth: .infinity)
        .background { ZStack { if look.plain { Rectangle().fill(.bar) } else { Rectangle().fill(.regularMaterial) } }.ignoresSafeArea() }
        .onChange(of: draft.text) { text in
            if !text.isEmpty { withAnimation(.easeOut(duration: 0.15)) { open = false } } else { withAnimation(.easeOut(duration: 0.15)) { open = true } }
            draft.composing(!text.isEmpty && draft.editing == nil, model, spot.id)
            draft.save(keep, spot.id)
        }
        .onChange(of: chat.rows) { draft.found($0) }
        .onChange(of: photos) { items in if !items.isEmpty { photos = []; Task { await take(items) } } }
        .photosPicker(isPresented: $choosing, selection: $photos, maxSelectionCount: 10, matching: .any(of: [.images, .videos]))
        .fileImporter(isPresented: $files, allowedContentTypes: [.item], allowsMultipleSelection: true) { found in
            guard case .success(let urls) = found else { return }
            pick(urls.compactMap(Saving.copy))
        }
        .fullScreenCover(isPresented: $camera) { Camera { pick([$0]) }.ignoresSafeArea() }
        .asking($asked)
        .onDisappear { recorder.discard() }
    }

    private func pick(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        draft.picked = urls
        sheet = .files
    }

    private func take(_ items: [PhotosPickerItem]) async {
        var urls: [URL] = []
        for item in items { if let file = try? await item.loadTransferable(type: Picked.self) { urls.append(file.url) } }
        if urls.count < items.count { Toast.say(urls.isEmpty ? "Couldn’t read this." : "Couldn’t read everything you picked.") }
        pick(urls)
    }

    @ViewBuilder private var above: some View {
        if let message = draft.editing { header("Edit message", message.short) { draft.stopEditing() } }
        else if let message = draft.replying { header("Replying to " + (message.own ? "yourself" : message.senderName ?? "this message"), message.short) { draft.stopReplying() } }
    }

    private func header(_ title: String, _ text: String, close: @escaping () -> Void) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.footnote.bold())
                Text(text).font(.footnote).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Button(action: close) { Image(systemName: "xmark").font(.footnote.bold()).padding(8) }.accessibilityLabel("Cancel")
        }
        .padding(.horizontal, 16).padding(.top, 8)
    }

    private var bar: some View {
        HStack(alignment: .bottom, spacing: 4) {
            if draft.editing == nil {
                if open {
                    Menu {
                        Button { files = true } label: { Label("File", systemImage: "doc") }
                        Button { sheet = .stickers(gifs: false) } label: { Label("Stickers", systemImage: "face.smiling") }
                        Button { sheet = .stickers(gifs: true) } label: { Label("GIFs", systemImage: "sparkles.rectangle.stack") }
                        if sealed { Button(action: place) { Label("Location", systemImage: "location") } }
                        if chat.kind == 1 { Button { sheet = .contact } label: { Label("Share contact", systemImage: "person.crop.circle") } }
                        if chat.info?.polls == true { Button { sheet = .poll } label: { Label("Poll", systemImage: "chart.bar") } }
                    } label: { icon("plus.circle.fill") }
                    .accessibilityLabel("More")
                    Button { if UIImagePickerController.isSourceTypeAvailable(.camera) { camera = true } } label: { icon("camera.fill") }.accessibilityLabel("Camera")
                    Button { choosing = true } label: { icon("photo.fill") }.accessibilityLabel("Photos and videos")
                    Button { Task { if let file = outbox.place("m4a") { model.player.stop(); await recorder.start(at: file) } } } label: { icon("mic.fill") }.accessibilityLabel("Record a voice message")
                } else {
                    Button { withAnimation(.easeOut(duration: 0.15)) { open = true } } label: { icon("chevron.right") }.accessibilityLabel("Show attachments")
                }
            }
            HStack(alignment: .bottom, spacing: 0) {
                MessageBox(text: $draft.text, mentions: $draft.mentions, query: $draft.query, focused: $draft.focused, accent: UIColor(look.accent),
                           pasted: { pick($0) }, hand: draft.hand)
                    .background(alignment: .leading) { if draft.text.isEmpty { Text("Message").foregroundStyle(.secondary).padding(.leading, 13).allowsHitTesting(false).accessibilityHidden(true) } }
                if draft.editing == nil {
                    Button { sheet = .stickers(gifs: false) } label: { Image(systemName: "face.smiling").font(.system(size: 21)).frame(width: 34, height: 36) }.accessibilityLabel("Stickers and GIFs")
                }
            }
            .background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 19, style: .continuous))
            .padding(.vertical, 1)
            if draft.words.isEmpty && draft.editing == nil { quick } else {
                Button(action: send) { icon(draft.editing == nil ? "paperplane.fill" : "checkmark.circle.fill") }.disabled(draft.words.isEmpty || chat.kind == nil)
                    .accessibilityLabel(draft.editing == nil ? "Send" : "Save")
            }
        }
        .tint(look.accent).padding(.horizontal, 8).padding(.vertical, 6)
    }

    private func icon(_ name: String) -> some View { Image(systemName: name).font(.system(size: 21)).frame(width: 36, height: 38).contentShape(Rectangle()) }

    /// A tap sends it. Held, it swells like a balloon and is sent in the size it got to; held too long, it pops and
    /// nothing is sent. The sizes and times are those of Android and the desktop.
    private var quick: some View {
        Text(look.emoji).font(.system(size: 25)).frame(width: 40, height: 38).contentShape(Rectangle())
            .overlay(alignment: .bottomTrailing) { if let swelling { balloon(swelling) } }
            .gesture(DragGesture(minimumDistance: 0).onChanged { _ in
                guard growing == nil else { return }
                growing = Task {
                    // An encrypted chat takes only the usual size.
                    guard !sealed, await rested(400) else { return }
                    swelling = Date()
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    guard await rested(UInt64(Balloon.lasts * 1000)) else { return }
                    (swelling, popped) = (nil, true)
                    UIImpactFeedbackGenerator(style: .rigid).impactOccurred()
                }
            }.onEnded { drag in
                growing?.cancel()
                let large = swelling.map { Balloon.size(Date().timeIntervalSince($0)) } ?? 0, burst = popped
                (growing, swelling, popped) = (nil, nil, false)
                // Slid away or popped: nothing is sent.
                guard !burst, abs(drag.translation.width) < 60, abs(drag.translation.height) < 60, chat.kind != nil else { return }
                post(Outbox.Item(thread: spot.id, text: look.emoji, size: large))
            })
            .accessibilityElement(children: .ignore).accessibilityLabel("Send \(look.emoji)").accessibilityAddTraits(.isButton)
            .accessibilityAction { post(Outbox.Item(thread: spot.id, text: look.emoji)) }
    }

    /// Whether the finger stayed for so many milliseconds.
    private func rested(_ time: UInt64) async -> Bool {
        try? await Task.sleep(nanoseconds: time * 1_000_000)
        return !Task.isCancelled
    }

    /// Drawn above the button, over the end of the chat.
    private func balloon(_ since: Date) -> some View {
        TimelineView(.animation) { time in
            let past = max(0, time.date.timeIntervalSince(since))
            Text(look.emoji).font(.system(size: 44 * Balloon.most)).fixedSize()
                .rotationEffect(.degrees(still ? 0 : Balloon.shake(past)), anchor: .bottom)
                .scaleEffect(Balloon.swelled(past) / Balloon.most, anchor: .bottomTrailing)
        }
        .offset(y: -48).allowsHitTesting(false).transition(.opacity)
    }

    private var recording: some View {
        HStack(spacing: 12) {
            Button { recorder.discard() } label: { icon("trash.fill") }.accessibilityLabel("Delete recording")
            HStack {
                Bars(bars: Array(recorder.levels.suffix(60)), part: 1, color: look.ownInk)
                Text(Words.clock(recorder.seconds)).font(.footnote.monospacedDigit()).foregroundStyle(look.ownInk)
            }
            .padding(.horizontal, 14).padding(.vertical, 4).background(look.accent, in: Capsule())
            Button {
                if let file = recorder.finish() { post(Outbox.Item(thread: spot.id, file: file)) } else { Toast.say("That was too short.") }
            } label: { icon("paperplane.fill") }.accessibilityLabel("Send voice message")
        }
        .tint(look.accent).padding(.horizontal, 10).padding(.vertical, 6)
    }

    private func post(_ item: Outbox.Item) {
        outbox.send(item)
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        sent()
    }

    /// The box is empty again at once; the outbox does the rest.
    private func send() {
        // The last emoticon has nothing typed after it.
        if draft.editing == nil, let (range, emoji) = Emoticons.found(draft.text, closed: false, draft.mentions) {
            draft.text = (draft.text as NSString).replacingCharacters(in: range, with: emoji)
        }
        let words = draft.words
        guard !words.isEmpty else { return }
        if words.utf8.count > 20_000 { Toast.say("This message is too long."); return }
        if let message = draft.editing {
            draft.stopEditing()
            if words != message.body { Task { await outbox.act("edit", ["message": message.id, "text": words], message: message.id, in: spot.id, failed: "Couldn’t edit this message.") } }
            return
        }
        // Names count from the start of what is sent.
        let lead = (draft.text as NSString).range(of: words).location, length = (words as NSString).length
        let mentions = draft.mentions.map { Keep.Mention(person: $0.person, at: $0.at - lead, length: $0.length) }.filter { $0.at >= 0 && $0.at + $0.length <= length }
        let reply = draft.replying
        post(Outbox.Item(thread: spot.id, text: words, mentions: mentions, reply: reply?.id, replyName: reply?.own == true ? "You" : reply?.senderName, replyText: reply?.short))
        draft.clear()
    }

    private func place() {
        asked = Question(title: "Send your current location?", text: "Everyone in this chat can see it.", button: "Send") {
            guard let found = await finder.find() else { Toast.say("Couldn’t find your location. Check that Pigeon may use it in Settings."); return }
            post(Outbox.Item(thread: spot.id, place: [found.latitude, found.longitude]))
        }
    }

    /// Who can be named after an "@".
    private struct People: View {
        let query: String, members: [Info.Member], me: String
        let choose: (String, String) -> Void

        var body: some View {
            let found = members.filter { $0.id != me && (query.isEmpty || fits($0.shown) || fits($0.name)) }
            let all = query.isEmpty || "everyone".hasPrefix(query.lowercased())
            if !found.isEmpty || all {
                ScrollView {
                    VStack(spacing: 0) {
                        if all { row("everyone", "Mention everyone in this chat", "everyone", "", Image(systemName: "at.circle.fill")) }
                        ForEach(found.prefix(20)) { row($0.shown, $0.name == $0.shown ? "" : $0.name, called($0), $0.id, nil) }
                    }
                }
                .frame(maxHeight: 200).fixedSize(horizontal: false, vertical: true)
            }
        }

        /// The chat's name for them, unless only their own fits what was typed.
        private func called(_ member: Info.Member) -> String { query.isEmpty || fits(member.shown) || !fits(member.name) ? member.shown : member.name }

        private func row(_ name: String, _ under: String, _ written: String, _ id: String, _ image: Image?) -> some View {
            Button { choose(id, written) } label: {
                HStack {
                    if let image { image.font(.system(size: 30)).frame(width: 32, height: 32) } else { Face(person: id, name: name, size: 32) }
                    VStack(alignment: .leading, spacing: 0) {
                        Text(name)
                        if !under.isEmpty { Text(under).font(.caption).foregroundStyle(.secondary) }
                    }
                    .lineLimit(1)
                    Spacer()
                }
                .padding(.horizontal, 16).padding(.vertical, 6).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }

        private func fits(_ name: String) -> Bool { name.split(separator: " ").contains { $0.range(of: query, options: [.caseInsensitive, .diacriticInsensitive, .anchored]) != nil } }
    }
}

/// A photo or video from the library, as a file of its own.
struct Picked: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { Picked(url: try copy($0.file)) }
        FileRepresentation(importedContentType: .image) { Picked(url: try copy($0.file)) }
    }

    private static func copy(_ file: URL) throws -> URL {
        let to = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: to, withIntermediateDirectories: true)
        let place = to.appendingPathComponent(file.lastPathComponent)
        try FileManager.default.copyItem(at: file, to: place)
        return place
    }
}

/// The system's camera, for a photo or a video.
struct Camera: UIViewControllerRepresentable {
    @Environment(\.dismiss) private var dismiss
    let taken: (URL) -> Void

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let camera = UIImagePickerController()
        camera.sourceType = .camera
        camera.mediaTypes = [UTType.image.identifier, UTType.movie.identifier]
        camera.videoMaximumDuration = 300
        camera.delegate = context.coordinator
        return camera
    }

    func updateUIViewController(_ camera: UIImagePickerController, context: Context) {}
    func makeCoordinator() -> Minder { Minder(self) }

    final class Minder: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let camera: Camera
        init(_ camera: Camera) { self.camera = camera }

        func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
            camera.dismiss()
            if let movie = info[.mediaURL] as? URL { camera.taken(Saving.copy(movie) ?? movie); return }
            guard let image = info[.originalImage] as? UIImage, let data = image.jpegData(compressionQuality: 0.95) else { return }
            let file = FileManager.default.temporaryDirectory.appendingPathComponent("Photo-\(UUID().uuidString.prefix(8)).jpg")
            if (try? data.write(to: file)) != nil { camera.taken(file) }
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { camera.dismiss() }
    }
}

/// Where this device is, once.
@MainActor final class PlaceFinder: NSObject, ObservableObject, CLLocationManagerDelegate {
    private let manager = CLLocationManager()
    private var next: CheckedContinuation<CLLocationCoordinate2D?, Never>?

    func find() async -> CLLocationCoordinate2D? {
        guard next == nil else { return nil }
        manager.delegate = self
        manager.desiredAccuracy = kCLLocationAccuracyNearestTenMeters
        return await withCheckedContinuation { next in
            self.next = next
            if manager.authorizationStatus == .notDetermined { manager.requestWhenInUseAuthorization() } else { manager.requestLocation() }
        }
    }

    private func done(_ place: CLLocationCoordinate2D?) { next?.resume(returning: place); next = nil }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        let status = manager.authorizationStatus
        Task { @MainActor in
            guard self.next != nil else { return }
            if status == .authorizedWhenInUse || status == .authorizedAlways { self.manager.requestLocation() } else if status != .notDetermined { self.done(nil) }
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        let place = locations.last?.coordinate
        Task { @MainActor in self.done(place) }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) { Task { @MainActor in self.done(nil) } }
}
