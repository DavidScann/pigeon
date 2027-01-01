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
            Section("Chats") { StorySettings() }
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
        case "registering": return "Turning on…"
        case "not_registered": return "Device not connected"
        case "connecting": return "Connecting…"
        case "failed": return "Couldn’t connect"
        default: return model.online ? "Off" : "Connecting…"
        }
    }
}

/// Opened from the inbox, any encrypted chat or Settings. The PIN only lives in this view
/// until the user confirms, navigates away or the device/session changes.
struct RestoreView: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var restore: HistoryRestore
    @EnvironmentObject private var keep: Keep
    @Environment(\.scenePhase) private var scene
    @Environment(\.dismiss) private var dismiss
    @FocusState private var typing: Bool
    @State private var pin = ""
    @State private var asked: Question?
    @State private var retrying = false

    private var ready: Bool { model.online && model.historyReady && model.encryption == "online" && !model.hidden && !model.accountBusy }
    private var prompt: Bool { ready && restore.status?.asksPIN == true && scene == .active }
    private var joined: Bool { restore.status?.stage == .joined }

    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                Image(systemName: joined ? "checkmark.shield.fill" : "lock.shield.fill")
                    .font(.system(size: 42)).foregroundStyle(joined ? Color.green : Color.pigeon)
                    .frame(width: 88, height: 88).background(Color(.secondarySystemFill), in: Circle())
                    .padding(.top, 24).accessibilityHidden(true)
                Text(joined ? "History connected" : "Restore chat history").font(.title.bold())
                    .accessibilityAddTraits(.isHeader)
                if !ready { disconnected }
                else if let status = restore.status {
                    Text(status.detail).foregroundStyle(.secondary)
                    if status.asksPIN { entry }
                    if let tries = status.tries, status.asksPIN || status.stage == .fewTries {
                        Text(tries == 1 ? "1 PIN attempt left" : "\(max(0, tries)) PIN attempts left")
                            .font(.subheadline.weight(.medium))
                    }
                    if restore.submissionError {
                        Text("Couldn’t start that step. Check your connection. A PIN Messenger already refused won’t be tried again.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                    if status.stage == .working { ProgressView() }
                    if status.asksPIN || status.stage == .unknown || status.stage == .unsettled || status.stage == .failed {
                        Button { press(status) } label: {
                            Text(status.asksPIN ? "Restore now" : status.stage == .unknown ? "Continue" : "Try again")
                                .font(.headline).frame(maxWidth: .infinity).padding(.vertical, 7)
                        }
                        .buttonStyle(.borderedProminent).buttonBorderShape(.capsule)
                        .disabled(status.asksPIN && pin.utf8.count != 6).accessibilityIdentifier("restore.submit")
                    }
                    if status.asksPIN {
                        Text("Use the six-digit PIN you set up in Messenger for end-to-end encrypted chats. Pigeon doesn’t save your PIN.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                } else { ProgressView("Checking your secure storage…") }
                Button(prompt ? "Not now" : "Done") { dismiss() }
                    .font(.body.weight(.semibold)).frame(minHeight: 44).accessibilityIdentifier("restore.close")
            }
            .multilineTextAlignment(.center).padding(24).frame(maxWidth: 460).frame(maxWidth: .infinity)
        }
        .tint(Color.pigeon).navigationBarTitleDisplayMode(.inline).toolbar(.hidden, for: .tabBar)
        .asking($asked)
        .task(id: prompt) {
            guard prompt else { clear(); return }
            if keep.saved.offeredRestore != true {
                keep.change { $0.offeredRestore = true }
                keep.write()
            }
            typing = true
        }
        .onChange(of: model.session) { _ in clear() }
        .onDisappear { clear() }
    }

    private var entry: some View {
        SecureField("Enter your PIN", text: $pin)
            .keyboardType(.numberPad).textContentType(.oneTimeCode).font(.title.monospacedDigit())
            .padding(14).background(Color(.secondarySystemFill), in: RoundedRectangle(cornerRadius: 16))
            .frame(maxWidth: 268).focused($typing).privacySensitive()
            .accessibilityIdentifier("restore.pin")
            .onChange(of: pin) { value in
                let digits = String(value.filter { $0.isASCII && $0.isNumber }.prefix(6))
                if value != digits { pin = digits }
            }
    }

    @ViewBuilder private var disconnected: some View {
        if model.online && !model.historyReady {
            Text("Messenger connected to chats but didn’t start the history service. Reconnect to check your secure storage.")
                .foregroundStyle(.secondary)
            Button("Reconnect") { Task { await model.reconnectEncryptedChats() } }.buttonStyle(.borderedProminent)
        } else if model.online && ["connecting", "registering"].contains(model.encryption) {
            ProgressView("Connecting to encrypted chats…")
        } else {
            Text(model.expired ? "Log in again to restore your chat history." : "Connect to Messenger and enable encrypted chats to restore older messages.")
                .foregroundStyle(.secondary)
            if !model.expired {
                Button(model.encryption == "not_registered" ? "Enable encrypted chats" : "Reconnect") {
                    retrying = true
                    Task { await model.reconnectEncryptedChats(); retrying = false }
                }.buttonStyle(.borderedProminent).disabled(retrying)
            }
        }
    }

    private func clear() { pin = ""; asked = nil; typing = false }

    private func press(_ status: HistoryRestore.Status) {
        guard ready, let origin = restore.scope else { clear(); return }
        typing = false
        if status.asksPIN {
            asked = Question(title: "Add this device to your secure storage?",
                text: "This uses one PIN attempt. If it’s correct, Messenger adds this device to your secure storage. Pigeon can’t remove it again.",
                button: "Restore now") {
                guard prompt else { clear(); return }
                let entered = pin
                clear()
                await restore.submit(model, origin: origin, expected: status, pin: entered)
            }
        } else {
            Task { await restore.submit(model, origin: origin, expected: status) }
        }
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
