import LocalAuthentication
import SwiftUI

struct SettingsView: View {
    @EnvironmentObject private var model: Model
    @AppStorage(Choice.dark) private var dark = 0
    @AppStorage(Choice.notices) private var notices = false
    @AppStorage(Choice.dataSaver) private var dataSaver = false
    @AppStorage(Choice.savePhotos) private var savePhotos = false
    @AppStorage(Choice.emoticons) private var emoticons = true
    @AppStorage(Choice.seeActive) private var seeActive = true
    @AppStorage(Choice.lock) private var lock = false
    @AppStorage(Choice.lockAfter) private var lockAfter = 0
    @State private var status: Bool?
    @State private var changing = false
    @State private var asked: Question?
    @State private var busy = false

    var body: some View {
        Form {
            Section {
                Picker("Dark mode", selection: $dark) { Text("System").tag(0); Text("On").tag(1); Text("Off").tag(2) }
                AppIconPicker()
                Toggle("Notifications", isOn: Binding { notices } set: { on in if on { Task { await allow() } } else { notices = false; Notices.privacyChanged() } })
                if notices {
                    note("Notification previews", "Show names, message text and reaction alerts for this account when Pigeon is unlocked",
                         Binding { model.notificationPreviews } set: { model.setNotificationPreviews($0) })
                        .accessibilityIdentifier("privacy.previews")
                        .disabled(model.account == nil || model.accountBusy)
                }
                note("Data saver", "Tap to download media on mobile data. Low Data Mode also works on Wi-Fi.", $dataSaver)
                    .onChange(of: dataSaver) { _ in model.updateDataSaver() }
                note("Save photos", "Save new photos you receive from now on", Binding { savePhotos } set: { on in
                    Choice.chooseSavePhotos(on)
                    savePhotos = on
                })
                note("Convert emoticons", "Turn :) into 🙂 as you type", $emoticons)
            } header: { Text("Preferences") } footer: {
                Text("Pigeon tells you of new messages and reactions while it is open. When it is closed, iPhone decides when it may look for new ones, so notifications can come late or not at all. App lock hides background previews and disables notification actions.")
            }
            Section {
                note("Allow sending", "Send messages, attachments and reactions in supported chats",
                     Binding { model.sendingAllowed } set: { model.setSending($0) })
                    .accessibilityIdentifier("sending.allowed")
                    .disabled(model.account == nil || model.accountBusy)
            } header: { Text("Sending") } footer: {
                Text("Turn this off to pause queued messages and stop sending read marks in unencrypted chats. Turn it back on to resume the queue. Messages already sent to Messenger may still arrive. This setting applies to this account.")
            }
            Section("Privacy & safety") {
                if let status {
                    Toggle(isOn: Binding { status } set: { on in if on { Task { await setStatus(true) } } else { asked = Question(title: "Turn off Active Status?",
                        text: "Your friends and contacts won't see when you're active or recently active. You'll still appear active in any other apps where Active Status is on.", button: "Turn off") { await setStatus(false) } } }) {
                        words("Active Status", "Show when you're active or recently active. You'll also see when others are.")
                    }
                    .disabled(changing)
                }
                note("See when others are active", status == false ? "Turn on Active Status to see when others are active" : "Show when others are active or recently active", $seeActive)
                    .onChange(of: seeActive) { _ in Task { await model.tellPresence() } }
                note("Typing and read receipts", "Let others see when you type and when you have read their messages. Applies to this account.",
                     Binding { model.activitySharing } set: { model.setActivitySharing($0) })
                    .accessibilityIdentifier("privacy.activity")
                    .disabled(model.account == nil || model.accountBusy)
                Toggle(isOn: Binding { lock } set: { on in Task { if await Lock.passed("Turn app lock \(on ? "on" : "off")") { lock = on } } }) {
                    words("App lock", Lock.possible ? "Ask for Face ID, Touch ID or your passcode when you come back" : "Set a passcode on this device to use app lock.")
                }
                .disabled(!lock && !Lock.possible)
                .onChange(of: lock) { _ in Notices.privacyChanged() }
                if lock { Picker("Lock after", selection: $lockAfter) { Text("Immediately").tag(0); Text("After 1 minute").tag(1); Text("After 5 minutes").tag(5); Text("After 30 minutes").tag(30) } }
                ChatShortcutsSetting(account: model.account)
                NavigationLink("Blocked", value: Page.people(.blocked))
                NavigationLink("Restricted profiles", value: Page.people(.restricted))
                Button { if let url = URL(string: "https://www.facebook.com/settings?tab=how_people_find_and_contact_you") { UIApplication.shared.open(url) } } label: { words("Message delivery", "Choose who can message you. Opens Facebook’s settings.") }.tint(.primary)
            }
            Section("Experimental") { StorySettings() }
            Section("Encrypted chats") {
                LabeledContent("End-to-end encryption", value: encryption)
                NavigationLink(value: Page.restore) { words("Restore chat history", "See older messages of end-to-end encrypted chats on this device") }
            }
            Section {
                LabeledContent("Connection", value: model.expired ? "Session expired" : model.online ? "Connected" : model.notice == "Connecting…" ? "Connecting…" : "Disconnected")
                Button("Log out", role: .destructive) {
                    asked = Question(title: "Log out?", text: "Removed from this device: your sign-in, your chats, unsent drafts and the keys for encrypted chats.", button: "Log out", danger: true) { busy = true; await model.signOut(); busy = false }
                }
                .disabled(busy)
                LabeledContent("App version", value: "\(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "") (\(Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? ""))")
            } header: { Text("Account") } footer: { Text("Unofficial. Not made by Meta.") }
        }
        .navigationTitle("Settings").navigationBarTitleDisplayMode(.inline)
        .overlay { if busy { ProgressView() } }
        .asking($asked)
        .task(id: model.online) { if model.online { status = (try? await model.ask("active_status", slow: true))?["on"] as? Bool ?? status } }
    }

    private func words(_ title: String, _ about: String) -> some View {
        VStack(alignment: .leading, spacing: 2) { Text(title); Text(about).font(.caption).foregroundStyle(.secondary) }
    }

    private func note(_ title: String, _ about: String, _ on: Binding<Bool>) -> some View { Toggle(isOn: on) { words(title, about) } }

    private func allow() async {
        if await Notices.allow() { notices = true; Notices.privacyChanged(); Notices.schedule(); return }
        asked = Question(title: "Notifications are off", text: "Turn on notifications for Pigeon in your device’s settings.", button: "Settings") {
            if let url = URL(string: UIApplication.openSettingsURLString) { await UIApplication.shared.open(url) }
        }
    }

    private func setStatus(_ on: Bool) async {
        changing = true
        defer { changing = false }
        let said = (try? await model.ask("set_active_status", ["on": on], slow: true))?["lines"] as? [String] ?? ["refused", ""]
        switch said.first {
        case "done": Toast.say("Successfully updated Active Status"); status = said.last == "on" ? true : said.last == "off" ? false : on
        case "refused": Toast.say("Nothing was changed. Wait until you are connected.")
        case "unavailable": Toast.say("Nothing was changed. Your Active Status settings could not be read yet.")
        default: Toast.say("Error while trying to update Active Status")
        }
        if let read = said.last, !read.isEmpty { status = read == "on" }
    }

    private var encryption: String {
        switch model.encryption {
        case "online": return "On"
        case "registering", "not_registered": return "Turning on…"
        case "connecting": return "Connecting…"
        case "failed": return "Couldn’t connect"
        default: return model.online ? "Off" : "Connecting…"
        }
    }
}

/// Older messages of encrypted chats lie in the account's secure storage, behind its PIN. The PIN is
/// asked for each time and never kept.
struct RestoreView: View {
    @EnvironmentObject private var model: Model
    @State private var stage: Int?
    @State private var tries: Int?
    @State private var why = ""
    @State private var pin = ""
    @State private var looking = true
    @State private var asked: Question?
    @FocusState private var typing: Bool

    private var ready: Bool { model.online && model.encryption == "online" }
    private var asksPin: Bool { stage == 2 || stage == 7 }

    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                Image(systemName: "lock.shield").font(.system(size: 46)).foregroundStyle(Color.pigeon).padding(.top, 28)
                Text("Restore chat history").font(.title2.bold())
                Text("Personal chats are secured with end-to-end encryption, so you need to restore chat history when you switch devices.")
                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
                if !ready { Text("Connect to Messenger, with encrypted chats turned on, to restore.").multilineTextAlignment(.center) } else {
                    if asksPin {
                        SecureField("Enter your PIN", text: $pin).keyboardType(.numberPad).textContentType(.oneTimeCode).multilineTextAlignment(.center).font(.title3.monospacedDigit())
                            .padding(12).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 12)).frame(maxWidth: 220).focused($typing)
                            .onChange(of: pin) { text in
                                let digits = String(text.filter { $0.isASCII && $0.isNumber }.prefix(6))
                                if digits != text { pin = digits }
                            }
                    }
                    if !line.isEmpty { Text(line).multilineTextAlignment(.center) }
                    if stage == 1 { ProgressView() }
                    if let action {
                        Button(action: press) { Text(action).font(.headline).frame(maxWidth: .infinity).padding(.vertical, 6) }
                            .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(Color.pigeon).disabled(asksPin && pin.count != 6)
                    }
                }
            }
            .padding(24).frame(maxWidth: 480).frame(maxWidth: .infinity)
        }
        .navigationBarTitleDisplayMode(.inline)
        .asking($asked)
        .task(id: ready) {
            while ready && !Task.isCancelled {
                if let row = try? await model.ask("restore_state") { (stage, tries, why) = (row.number("stage"), row["tries"] as? Int, row.text("why")) }
                try? await Task.sleep(nanoseconds: 600_000_000)
            }
        }
        .onDisappear { pin = "" }
    }

    private var left: String { tries.map { $0 == 1 ? "1 PIN try is left." : "\($0) PIN tries are left." } ?? "" }

    private var line: String {
        switch stage {
        case 1: return looking ? "Checking your secure storage…" : "Restoring… Keep the app open."
        case 2: return left
        case 3: return "Chat history can be restored on this device. Older messages load when you scroll up in an end-to-end encrypted chat."
        case 4: return "This account has no secure storage, so there is nothing to restore."
        case 5: return "Your secure storage has no PIN. This app can only restore with a PIN."
        case 6: return (tries == nil ? "Messenger does not say how many PIN tries are left." : left) + " This app stops here so that you are not locked out. Restore in Messenger instead."
        case 7: return "Incorrect PIN. " + left
        case 8: return "Messenger did not confirm adding this device. Trying again sends the same request, so the device is not added twice."
        case 9: return "Couldn’t restore your chats" + (why.isEmpty ? "." : " (\(why)).")
        default: return ""
        }
    }

    private var action: String? {
        switch stage {
        case 0: return "Continue"
        case 2, 7: return "Restore now"
        case 8, 9: return "Try again"
        default: return nil
        }
    }

    private func press() {
        typing = false
        if asksPin {
            asked = Question(title: "Add this device to your secure storage?",
                text: "This uses one of your " + (tries.map { "\($0) " } ?? "") + "PIN tries. If the PIN is right, this device is added to the devices of your secure storage. This app can’t remove it again.",
                button: "Restore now") {
                let entered = pin
                pin = ""
                looking = false
                await begin("restore_pin", ["pin": entered])
            }
        } else {
            looking = stage != 8
            Task { await begin(stage == 8 ? "restore_settle" : "restore_look", [:]) }
        }
    }

    private func begin(_ what: String, _ fields: [String: Any?]) async {
        if (try? await model.ask(what, fields))?.flag("started") != true { Toast.say("That could not be started. Check the connection. A PIN that was just refused is not tried again.") }
    }
}

struct PeopleListView: View {
    @EnvironmentObject private var model: Model
    let list: PeopleList
    @State private var people: [Person]?
    @State private var asked: Question?

    private var blocked: Bool { list == .blocked }

    var body: some View {
        List {
            Section {
                ForEach(people ?? []) { person in
                    HStack {
                        Face(person: person.id, name: person.name, size: 40)
                        Text(person.name)
                        Spacer()
                        Button(blocked ? "Unblock" : "Unrestrict") { undo(person) }.buttonStyle(.bordered).buttonBorderShape(.capsule)
                    }
                }
            } footer: { Text(blocked ? "People you blocked on Messenger, and people this app has seen." : "Chats with people you restrict will appear here instead of your inbox.") }
        }
        .overlay { if people == nil { ProgressView() } else if people?.isEmpty == true { Text(blocked ? "You haven't blocked anyone" : "You haven't restricted anyone").foregroundStyle(.secondary) } }
        .navigationTitle(blocked ? "Blocked" : "Restricted profiles").navigationBarTitleDisplayMode(.inline)
        .asking($asked)
        .task(id: model.revision) { await read() }
    }

    private func read() async {
        var found = (try? await model.ask(blocked ? "blocked" : "restricted"))?.rows("people").map(Person.init) ?? []
        if people == nil && !found.isEmpty { people = found }
        if blocked, model.online, let more = try? await model.ask("blocked_by_server", slow: true) {
            let ids = Set(found.map(\.id))
            found += more.rows("people").map(Person.init).filter { !ids.contains($0.id) }
        }
        if !Task.isCancelled { people = found }
    }

    private func undo(_ person: Person) {
        guard let id = Int(person.id) else { return }
        asked = Question(title: (blocked ? "Unblock " : "Unrestrict ") + person.name + "?", text: blocked ? "They will be able to message and call you again." : "Your chat with them will be back in your inbox.", button: blocked ? "Unblock" : "Unrestrict") {
            guard await model.change(blocked ? "unblock" : "unrestrict", ["person": id], in: "", done: blocked ? "Unblocked" : "Unrestricted") else { return }
            people?.removeAll { $0.id == person.id }
        }
    }
}
