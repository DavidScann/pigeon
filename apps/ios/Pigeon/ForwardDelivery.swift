import Foundation

/// Confirmation tracking for the forward sheet. Its journal contains no message content and is never replayed.
@MainActor final class ForwardDelivery {
    enum State: String, Codable {
        case submitting, sending, confirmed, failed, refused, unknown
        var pending: Bool { self == .submitting || self == .sending }

        static func outcome(_ row: [String: Any]) -> Self? {
            let state = row["state"] as? String ?? "", reason = row["reason"] as? String ?? ""
            if state == "failed" {
                // Android's NativeSendStatus: a socket write called `not_sent` may have left bytes.
                if reason == "rejected" { return .refused }
                return ["thread_changed", "not_your_message", "unknown_message", "upload_failed", "mention_changed",
                    "never_left", "cancelled", "set_incomplete"].contains(reason) ? .failed : .unknown
            }
            if state == "unconfirmed" { return .unknown }
            if state == "rejected" { return .refused }
            switch state {
            case "confirmed": return .confirmed
            case "not_sent": return .failed
            default: return nil
            }
        }
    }
    private struct Record: Codable { let id: UUID; let thread: String; var state: State; var request: Int? }
    private var records: [UUID: Record] = [:]
    private var waiting: [UUID: CheckedContinuation<State, Never>] = [:]
    private var news: [Int: State] = [:]
    private var journal: URL?
    private var generation = 0
    var context: Int { generation }
    var busy: Bool { records.values.contains { $0.state.pending } }

    func open(_ account: URL) {
        close()
        let directory = account.appendingPathComponent("forwarding", isDirectory: true)
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        journal = directory.appendingPathComponent("receipts.json")
        let saved = (try? Data(contentsOf: journal!)).flatMap { try? JSONDecoder().decode([Record].self, from: $0) } ?? []
        for var record in saved {
            if record.state.pending { record.state = .unknown }
            record.request = nil
            records[record.id] = record
        }
        // A restart never resends a request whose delivery is uncertain.
        _ = write()
    }

    func close() {
        lost()
        generation += 1
        records = [:]; news = [:]; journal = nil
    }

    func lost() {
        for id in Array(records.keys) where records[id]?.state.pending == true { finish(id, .unknown) }
        news = [:]
    }

    /// Mark the attempt durably before crossing the bridge. An unclassified bridge failure is uncertain.
    func send(in thread: String, current: () -> Bool, ask: () async throws -> [String: Any]) async -> State {
        guard current() else { return .failed }
        let id = UUID(), mine = generation
        records[id] = Record(id: id, thread: thread, state: .submitting)
        guard write() else { records[id] = nil; return .failed }
        do {
            let answer = try await ask()
            guard generation == mine else { return .unknown }
            guard current(), records[id]?.state == .submitting else { finish(id, .unknown); return .unknown }
            guard let request = answer["request"] as? Int, request > 0 else { finish(id, .unknown); return .unknown }
            records[id]?.request = request
            records[id]?.state = .sending
            guard write() else { finish(id, .unknown); return .unknown }
            if let state = news[request] { finish(id, state) }
        } catch {
            guard generation == mine else { return .unknown }
            let code = (error as? Engine.Refused)?.code ?? ""
            if code == "sending_off", records[id]?.state == .submitting {
                finish(id, .refused)
                return .refused
            }
            guard current(), records[id]?.state == .submitting else { finish(id, .unknown); return .unknown }
            let known = ["refused", "no_session", "read_only", "forward", "gone", "read", "file", "too_large", "thread", "path"]
            finish(id, known.contains(code) ? (code == "read_only" || code == "forward" || code == "gone" ? .refused : .failed) : .unknown)
        }
        guard let state = records[id]?.state else { return .unknown }
        if !state.pending { return state }
        return await withCheckedContinuation { waiting[id] = $0 }
    }

    func settle(_ rows: [[String: Any]]) {
        for row in rows {
            guard let request = row["request"] as? Int, let state = State.outcome(row) else { continue }
            news[request] = state
            for id in Array(records.keys) where records[id]?.request == request && records[id]?.state == .sending { finish(id, state) }
        }
        if news.count > 512 { news = [:] }
    }

    private func finish(_ id: UUID, _ state: State) {
        records[id]?.state = state
        _ = write()
        waiting.removeValue(forKey: id)?.resume(returning: state)
    }

    private func write() -> Bool {
        guard let journal else { return false }
        do {
            let data = try JSONEncoder().encode(Array(records.values))
            try data.write(to: journal, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            return true
        } catch { return false }
    }
}
