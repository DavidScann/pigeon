#!/usr/bin/env python3
"""Exercise production sending preference, model gates, composer and outbox without UIKit or Rust clients."""
import os
from pathlib import Path
import subprocess
import tempfile

ios = Path(__file__).resolve().parent.parent
host = ios / "HostTests"
compiler = os.environ.get("SWIFTC", "swiftc")
model = (ios / "Pigeon/Model.swift").read_text()
composer = (ios / "Pigeon/Composer.swift").read_text()

def body(text, start):
    begin = text.index(start)
    opening = text.index("{", begin)
    depth = 1
    end = opening + 1
    while depth:
        if text[end] == "{":
            depth += 1
        elif text[end] == "}":
            depth -= 1
        end += 1
    return text[begin:end]

methods = [body(model, token) for token in [
    "    func ask(", "    func requireSending(", "    func setSending(",
    "    func answer(", "    func change(", "    private static func applySending(",
    "    private static func applyActivity(", "    func setActivitySharing(", "    private func configureOutbox(",
]]
methods = [method.replace("private func configureOutbox(", "func configureOutbox(") for method in methods]
start = body(model, "        start: { entry in")
start = start[start.index("entry in") + len("entry in"):-1]
methods.append("    static func startEntry(_ entry: AccountStore.Entry) async throws -> Int {" + start + "\n    }")
draft = composer[composer.index("@MainActor final class Draft:"):composer.index("/// How a held emoji")]
actions = [body(composer, token).replace("private func", "func", 1) for token in [
    "    private func postAttachment(", "private func post(", "    private func send()",
    "    private func place()", "    private func record(", "    private func releaseRecording(",
]]
# The production view supplies this review-playback closure directly to VoiceRecordBar.
play = composer[composer.index("ink: look.ownInk, play: {") + len("ink: look.ownInk, play: {"):]
play = play[:play.index("}, send: {")]
actions.append("    func playReview() {" + play + "}\n")

with tempfile.TemporaryDirectory(prefix=".sending-", dir=host) as folder:
    folder = Path(folder)
    def snapshot(path):
        target = folder / path.name
        target.write_bytes(path.read_bytes())
        return str(target)
    production = folder / "SendingProduction.swift"
    production.write_text("import SwiftUI\n" + draft + "\n@MainActor extension Model {\n" +
                          "\n".join(methods) + "\n}\n@MainActor extension SendingComposer {\n" +
                          "\n".join(actions) + "\n}\n")
    cache = ["-module-cache-path", str(folder / "cache")]
    subprocess.run([compiler, "-swift-version", "5", "-emit-module", "-emit-library",
                    "-module-name", "SwiftUI", *cache, str(host / "OfflineSendSwiftUIHost.swift"),
                    "-o", str(folder / "libSwiftUI.so")], check=True, timeout=60)
    sources = [snapshot(ios / "Pigeon" / name) for name in
               ["Sending.swift", "AccountPrivacy.swift", "ActionRoutes.swift", "PendingAction.swift", "Outbox.swift", "ForwardDelivery.swift", "LinkDraft.swift", "AttachmentReply.swift"]]
    subprocess.run([compiler, "-swift-version", "5", "-warnings-as-errors", "-I", str(folder),
                    "-L", str(folder), "-lSwiftUI", "-Xlinker", "-rpath", "-Xlinker", str(folder),
                    *cache, *sources, snapshot(host / "SendingHost.swift"), str(production),
                    snapshot(host / "SendingTests.swift"), "-o", str(folder / "tests")], check=True, timeout=90)
    subprocess.run([str(folder / "tests"), str(folder)], check=True, timeout=30)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", *flags,
                        *[str(ios / "Pigeon" / name) for name in
                          ["Sending.swift", "Model.swift", "Composer.swift", "PendingAction.swift", "Outbox.swift", "SettingsView.swift"]]],
                       check=True, timeout=30)
