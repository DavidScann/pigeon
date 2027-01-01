import Foundation
import Glibc

/// Build with swiftc -swift-version 5 -parse-as-library -module-cache-path <cache> AttachmentReplyRun.swift -o <runner>,
/// then pass the absolute swiftc path to the runner. All generated files stay beside these tests.
@main enum AttachmentReplyRun {
    struct Failed: Error { let reason: String }

    static func main() {
        do { try check() }
        catch {
            FileHandle.standardError.write(Data("Attachment reply tests failed: \(error)\n".utf8))
            exit(1)
        }
    }

    private static func check() throws {
        guard CommandLine.arguments.count == 2 else { throw Failed(reason: "Pass the absolute Swift 5 compiler path") }
        let compiler = CommandLine.arguments[1]
        let tests = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let pigeon = tests.deletingLastPathComponent().appendingPathComponent("Pigeon")
        let output = tests.appendingPathComponent(".attachment-reply-" + UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: output) }
        func source(_ name: String) throws -> String { try String(contentsOf: pigeon.appendingPathComponent(name), encoding: .utf8) }
        func between(_ source: String, _ start: String, _ end: String) throws -> String {
            guard let begin = source.range(of: start), let finish = source.range(of: end, range: begin.upperBound..<source.endIndex) else {
                throw Failed(reason: "Production source boundary changed: " + start)
            }
            return String(source[begin.lowerBound..<finish.lowerBound])
        }
        let composer = try source("Composer.swift"), sheets = try source("Sheets.swift"), shelf = try source("Shelf.swift")
        let draft = try between(composer, "@MainActor final class Draft:", "\n/// How a held emoji")
        let voice = try between(composer, "    private func postAttachment(", "\n    /// The box is empty")
        let location = try between(composer, "    private func place() {", "\n    /// Who can be named")
        let filesSource = String(sheets[sheets.range(of: "struct SendFiles:")!.lowerBound...])
        let files = try between(filesSource, "    private func send() {", "\n}\n\n// MARK: Forwarding")
        let sent = try between(sheets, "    private func sentAttachment(", "\n}\n\n/// When to be reminded")
        let stickers = try between(shelf, "    private func send(_ item:", "\n    private struct Preview:")
        // Both recording affordances and the recent-sticker button must reach the tested methods.
        guard composer.components(separatedBy: "postAttachment(file)").count == 3,
              shelf.contains("sendRecent(thread: one.thread, message: one.id)"),
              sheets.components(separatedBy: "sent: sentAttachment").count == 3 else {
            throw Failed(reason: "An attachment entry point no longer uses the tested reply path")
        }
        let extracted = "import SwiftUI\n" + draft + [
            ("AttachmentReplyComposer", voice + location), ("AttachmentReplyFiles", files),
            ("AttachmentReplySheets", sent), ("AttachmentReplyShelf", stickers),
        ].map { name, body in
            "\n@MainActor extension " + name + " {\n" + body.replacingOccurrences(of: "private func", with: "func") + "\n}\n"
        }.joined()
        let production = output.appendingPathComponent("Production.swift")
        try extracted.write(to: production, atomically: true, encoding: .utf8)
        func run(_ executable: String, _ arguments: [String]) throws {
            // POSIX waiting also works in sandboxes where Foundation.Process cannot open its wakeup socket.
            let strings = ([executable] + arguments).map { strdup($0) }
            defer { for string in strings { free(string) } }
            var args = strings + [nil]
            var child: pid_t = 0
            let spawned = posix_spawn(&child, executable, nil, nil, &args, environ)
            guard spawned == 0 else { throw Failed(reason: "Could not start: " + executable) }
            var status: Int32 = 0
            while waitpid(child, &status, 0) == -1 {
                if errno != EINTR { throw Failed(reason: "Could not wait for: " + executable) }
            }
            guard status == 0 else { throw Failed(reason: "Command failed: " + executable) }
        }
        let modules = ["-module-cache-path", output.appendingPathComponent("modules").path]
        try run(compiler, ["-swift-version", "5", "-emit-module", "-emit-library", "-module-name", "SwiftUI"] + modules + [
            tests.appendingPathComponent("AttachmentReplySwiftUIHost.swift").path, "-o", output.appendingPathComponent("libSwiftUI.so").path,
        ])
        let binary = output.appendingPathComponent("attachment-reply-tests").path
        try run(compiler, ["-swift-version", "5", "-warnings-as-errors", "-D", "ATTACHMENT_REPLY_HOST",
                           "-I", output.path, "-L", output.path, "-lSwiftUI", "-Xlinker", "-rpath", "-Xlinker", output.path] + modules + [
            pigeon.appendingPathComponent("LinkDraft.swift").path, pigeon.appendingPathComponent("PendingAction.swift").path, pigeon.appendingPathComponent("Outbox.swift").path,
            pigeon.appendingPathComponent("PhotoBatch.swift").path, pigeon.appendingPathComponent("StickerSend.swift").path,
            pigeon.appendingPathComponent("ForwardDelivery.swift").path,
            pigeon.appendingPathComponent("AttachmentReply.swift").path, tests.appendingPathComponent("AttachmentReplyHost.swift").path,
            production.path, tests.appendingPathComponent("AttachmentReplyTests.swift").path, "-o", binary,
        ])
        try run(binary, [output.path])
        for flags in [[], ["-D", "DEMO"]] {
            try run(compiler, ["-frontend", "-parse", "-swift-version", "5"] + flags +
                    ["AttachmentReply.swift", "Composer.swift", "Outbox.swift", "Shelf.swift", "Sheets.swift", "ChatView.swift"].map { pigeon.appendingPathComponent($0).path })
        }
        print("Attachment reply production Swift parsing passed (normal and DEMO)")
    }
}
