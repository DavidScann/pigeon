import SwiftUI

/// One source of truth for the login offer, Settings and conversations.
/// Only the read-only lookup starts automatically. PIN and settlement need a button press.
@MainActor final class HistoryRestore: ObservableObject {
    enum Stage: Int {
        case unknown, working, ready, joined, noBackup, noPIN, fewTries, wrongPIN, unsettled, failed
    }
    struct Scope: Equatable {
        let generation, session: Int
        @MainActor init?(_ model: Model) {
            guard model.account != nil, let session = model.session else { return nil }
            self.generation = model.accountGeneration
            self.session = session
        }
    }
    struct Status: Equatable {
        let stage: Stage
        var tries: Int?
        var checking = false

        init(_ stage: Stage, tries: Int? = nil, checking: Bool = false) {
            self.stage = stage
            self.tries = tries
            self.checking = checking
        }
        init?(_ row: Row, checking: Bool) {
            guard let code = row["stage"] as? Int, let stage = Stage(rawValue: code) else { return nil }
            let tries = row["tries"] as? Int
            // The connector reserves the last three attempts for Messenger. Fail closed
            // if a future or malformed answer reports READY without a safe count.
            if stage == .ready || stage == .wrongPIN, (tries ?? 0) <= 3 {
                self.init(.fewTries, tries: tries)
            } else {
                self.init(stage, tries: tries, checking: stage == .working && checking)
            }
        }
        var asksPIN: Bool { stage == .ready || stage == .wrongPIN }
        var needsAttention: Bool { asksPIN || stage == .failed || stage == .unsettled || stage == .fewTries }

        var detail: String {
            switch stage {
            case .unknown: return "Check whether Messenger can restore older messages on this device."
            case .working: return checking ? "Checking your secure storage…" : "Restoring chat history… Keep Pigeon open."
            case .ready: return "Enter your Messenger PIN to see older messages on this device."
            case .wrongPIN: return "Incorrect PIN. Check your PIN before trying again."
            case .joined: return "Your history is connected. Open an encrypted chat and scroll up to load older messages."
            case .noBackup: return "Messenger has no secure storage for this account. There’s no history to restore."
            case .noPIN: return "This account’s secure storage doesn’t use a PIN. Restore your history in Messenger."
            case .fewTries: return "To keep you from getting locked out, Pigeon won’t try a PIN. Continue in Messenger."
            case .unsettled: return "Messenger didn’t confirm adding this device. You can resend the same request without adding it twice."
            case .failed: return "Couldn’t check or restore chat history. Check your connection and try again."
            }
        }
    }

    @Published private(set) var status: Status?
    @Published private(set) var submissionError = false
    private(set) var scope: Scope?
    private var pending = false
    private var history: Int?
    private var ticket = UUID()

    func reset() {
        ticket = UUID()
        scope = nil
        pending = false
        history = nil
        submissionError = false
        status = nil
    }

    private func available(_ model: Model, _ origin: Scope, observing: Bool = false) -> Bool {
        !Task.isCancelled && model.isCurrentAccount(origin.generation) && model.session == origin.session &&
            model.online && (model.encryption == "online" || (observing && status?.stage == .working)) && !model.hidden && model.shareReady
    }

    /// Called by the status watcher. Settled states need no more bridge traffic.
    func check(_ model: Model, history revision: Int) async {
        guard let origin = Scope(model), available(model, origin, observing: true) else { return }
        if origin != scope { reset(); scope = origin }
        guard !pending, status == nil || status?.stage == .working ||
                (status?.stage == .joined && history != revision) else { return }
        pending = true
        let mine = ticket
        defer { if mine == ticket { pending = false } }
        let row = try? await model.ask("restore_state")
        guard mine == ticket, available(model, origin, observing: true) else { return }
        history = revision
        guard let row, let read = Status(row, checking: status?.checking ?? true) else {
            status = Status(.failed)
            return
        }
        if read.stage == .unknown {
            guard available(model, origin) else { status = nil; return }
            await start("restore_look", [:], model, origin)
        } else if status != read {
            status = read
        }
    }

    /// The confirmation must still refer to the same device session and number of attempts.
    func submit(_ model: Model, origin: Scope, expected: Status, pin: String = "") async {
        guard !pending, origin == scope, status == expected, available(model, origin) else { return }
        let operation: String
        switch expected.stage {
        case .failed, .unknown: operation = "restore_look"
        case .unsettled: operation = "restore_settle"
        case .ready, .wrongPIN:
            guard pin.utf8.count == 6, pin.utf8.allSatisfy({ (48...57).contains($0) }) else { return }
            operation = "restore_pin"
        default: return
        }
        pending = true
        let mine = ticket
        defer { if mine == ticket { pending = false } }
        await start(operation, operation == "restore_pin" ? ["pin": pin] : [:], model, origin)
    }

    private func start(_ operation: String, _ fields: [String: Any?], _ model: Model, _ origin: Scope) async {
        let mine = ticket, previous = status
        submissionError = false
        status = Status(.working, checking: operation == "restore_look")
        let answer = try? await model.ask(operation, fields)
        guard mine == ticket, scope == origin else { return }
        // Only poll after an interruption. Never automatically repeat a PIN or settlement.
        guard available(model, origin) else { return }
        if answer?.flag("started") != true {
            status = previous ?? Status(.failed)
            submissionError = true
        }
    }
}
