import Foundation
import SwiftUI

/// One batch per destination, advanced only after confirmation. Definite failures resume at the unsent file.
@MainActor final class ForwardFlow: ObservableObject {
    enum State { case ready, waiting, sending, sent, failed, refused, unknown }
    struct Row {
        var state = State.ready
        var next = 0, count = 1
        var copy = false
        var encrypted: Bool?
        var left: String?
        var line = ""
    }
    struct Trouble: Error { let words: String; var skip = false }
    struct Prepared { let file: OutFile; var paths: [URL] = []; func clean() { for path in paths { try? FileManager.default.removeItem(at: path) } } }
    enum Payload { case named, text(String, forwarded: Bool, encrypted: Bool), file(OutFile, forwarded: Bool, encrypted: Bool) }
    struct Driver {
        var original: Bool
        var text: String?
        var current: () -> Bool
        var route: (String) async throws -> Int
        var count: () async throws -> Int
        var prepare: (Int, Bool) async throws -> Prepared
        var send: (String, Payload) async -> ForwardDelivery.State
    }
    @Published private(set) var rows: [String: Row] = [:]
    private var queue: [(String, Bool)] = []
    private var running = false, closed = false
    @Published var driver: Driver?

    func state(_ thread: String) -> State { rows[thread]?.state ?? .ready }
    func line(_ thread: String) -> String { rows[thread]?.line ?? "" }
    func button(_ thread: String) -> String {
        switch state(thread) {
        case .ready: return "Send"
        case .waiting: return "Waiting…"
        case .sending: return "Sending…"
        case .sent: return "Sent"
        case .failed: return "Retry"
        case .refused: return "Unavailable"
        case .unknown: return "Unconfirmed"
        }
    }
    func canSend(_ thread: String) -> Bool { !closed && driver != nil && [.ready, .failed].contains(state(thread)) }

    func press(_ thread: String, encrypted: Bool) {
        guard !thread.isEmpty, canSend(thread), let driver else { return }
        if let expected = rows[thread]?.encrypted, expected != encrypted {
            set(thread, .refused, "This chat changed. Open the list again.")
            return
        }
        if rows[thread] == nil { rows[thread] = Row() }
        rows[thread]?.encrypted = encrypted
        set(thread, .waiting, "Waiting…")
        queue.append((thread, encrypted))
        guard !running else { return }
        running = true
        Task {
            defer { running = false }
            while !closed && !queue.isEmpty {
                let (thread, encrypted) = queue.removeFirst()
                await run(thread, encrypted: encrypted, driver: driver)
            }
        }
    }

    func close() { closed = true; queue = [] }

    private func set(_ thread: String, _ state: State, _ line: String) {
        rows[thread]?.state = state; rows[thread]?.line = line
    }

    private func current(_ thread: String, _ driver: Driver) -> Bool {
        guard !closed && driver.current() else {
            if !closed { set(thread, .refused, "The account or connection changed. Open the list again.") }
            return false
        }
        return true
    }

    private func route(_ thread: String, encrypted: Bool, driver: Driver) async throws {
        let kind = try await driver.route(thread)
        guard current(thread, driver) else { throw Trouble(words: "Connection changed.") }
        guard kind == (encrypted ? 2 : 1) else {
            set(thread, .refused, "This chat changed or can’t receive messages. Open the list again.")
            throw Trouble(words: "This chat can’t receive messages.")
        }
    }

    private func run(_ thread: String, encrypted: Bool, driver: Driver) async {
        guard current(thread, driver) else { return }
        do {
            try await route(thread, encrypted: encrypted, driver: driver)
            if driver.original && !encrypted && rows[thread]?.copy == false {
                set(thread, .sending, "Sending…")
                let state = await driver.send(thread, .named)
                guard current(thread, driver) else { return }
                if state == .confirmed { set(thread, .sent, "Sent"); return }
                guard state == .failed || state == .refused else { finish(thread, state); return }
                rows[thread]?.copy = true
            }
            if let text = driver.text {
                try await route(thread, encrypted: encrypted, driver: driver)
                set(thread, .sending, "Sending…")
                let state = await driver.send(thread, .text(text, forwarded: driver.original, encrypted: encrypted))
                if current(thread, driver) { finish(thread, state) }
                return
            }
            let count = try await driver.count()
            guard current(thread, driver) else { return }
            guard count > 0 else { throw Trouble(words: "This file isn’t available right now.") }
            rows[thread]?.count = count
            while let row = rows[thread], row.next < count {
                try await route(thread, encrypted: encrypted, driver: driver)
                set(thread, .waiting, count == 1 ? "Preparing…" : "Preparing \(row.next + 1) of \(count)…")
                let prepared: Prepared
                do { prepared = try await driver.prepare(row.next, encrypted) }
                catch let error as Trouble where error.skip {
                    guard current(thread, driver) else { return }
                    rows[thread]?.left = error.words; rows[thread]?.next += 1
                    continue
                }
                defer { prepared.clean() }
                guard current(thread, driver) else { return }
                try await route(thread, encrypted: encrypted, driver: driver)
                set(thread, .sending, count == 1 ? "Sending…" : "Sending \(row.next + 1) of \(count)…")
                let state = await driver.send(thread, .file(prepared.file, forwarded: driver.original, encrypted: encrypted))
                guard current(thread, driver) else { return }
                guard state == .confirmed else { finish(thread, state); return }
                rows[thread]?.next += 1
            }
            if let left = rows[thread]?.left { set(thread, .refused, left) }
            else { set(thread, .sent, count == 1 ? "Sent" : "Sent \(count) files") }
        } catch {
            guard current(thread, driver), state(thread) != .refused else { return }
            if let error = error as? Engine.Refused, ["forward", "gone", "read_only"].contains(error.code) {
                set(thread, .refused, "The original is no longer available for forwarding.")
                return
            }
            set(thread, .failed, (error as? Trouble)?.words ?? "Couldn’t prepare this message. Try again.")
        }
    }

    private func finish(_ thread: String, _ state: ForwardDelivery.State) {
        let sent = rows[thread]?.next ?? 0
        let prefix = sent > 0 ? "\(sent) sent. " : ""
        switch state {
        case .confirmed: set(thread, .sent, "Sent")
        case .failed: set(thread, .failed, prefix + "Not sent. Try again.")
        case .refused: set(thread, .refused, prefix + "This message was refused.")
        default: set(thread, .unknown, prefix + "Messenger hasn’t confirmed this. Check the chat before sending again.")
        }
    }
}
