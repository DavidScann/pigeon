#!/usr/bin/env python3
"""Run actual media/voice action bodies against synthetic AV and willSet publishers; no Apple SDK."""
import os
from pathlib import Path
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
ios = tests.parent
compiler = os.environ.get("SWIFTC", "swiftc")


def between(text, first, last):
    return text[text.index(first):text.index(last, text.index(first))]


def platform_body(name):
    source = (ios / "Pigeon" / name).read_text()
    return "\n".join(line for line in source.splitlines() if not line.startswith(("#if", "#endif", "import ")))


voice = (ios / "Pigeon/Voice.swift").read_text()
voice = between(voice, "enum VoiceTimeline {", "/// The bars of a sound")
# Exercise the iOS call gate with the same production bodies on Linux.
voice = voice.replace("#if os(iOS)", "#if CALL_MEDIA_HOST")
voice = voice.replace("@objc private func ", "func ").replace("queue: .main", "queue: nil")
observer = between((ios / "Pigeon/CallMediaProtection.swift").read_text(),
                   "@MainActor final class CallMediaObserver", "@MainActor private struct CallMediaProtection")
phase = between((ios / "Pigeon/CallState.swift").read_text(), "enum CallPhase:", "struct CallRing:")
story_source = (ios / "Pigeon/StoryViewer.swift").read_text()
story = between(story_source,
                "@MainActor private final class StoryPlayback", "private struct StoryVideoSurface")
story = story.replace("@MainActor private final class", "@MainActor final class")
story_load = between(story_source, "    private func load(preserveContext:", "    private func tick(").replace("private func", "func")
story_actions = "@MainActor extension CallMediaStoryView {\n" + story_load + "\n}\n"

viewer = (ios / "Pigeon/Viewer.swift").read_text()
shown = viewer[viewer.index("    private struct Shown: View {"):]
stop = between(shown, "        private func stop() {", "        var body:").replace("private func", "func")
shown_task = between(shown, "            .task(id:", "            .onReceive(")
shown_task = shown_task.split("\n", 1)[1].rsplit("\n            }", 1)[0]
shown_actions = "@MainActor extension CallMediaShown {\n" + stop + "\nfunc load() async {\n" + shown_task + "\n}\n}\n"

once = between((ios / "Pigeon/Sheets.swift").read_text(), "struct OnceView: View {", "// MARK: Files to be sent")
once_methods = between(once, "    private var visible:", "    var body:").replace("private ", "")
once_task = once[once.index("        .task {\n") + len("        .task {\n"):once.index("\n        }\n    }\n\n    /// Counts as opened")]
opened = between(once, "    private func opened()", "    /// Gives a player").replace("private func", "func")
once_actions = "@MainActor extension CallMediaOnce {\n" + once_methods + opened + "\nfunc load() async {\n" + once_task + "\n}\n}\n"

# SwiftUI lifecycle wiring and privacy surfaces are not executable without its runtime.
assert "CallMedia.blockedNotification" in shown and "if player != nil || stream != nil { stop() }" in shown
assert "message.kind == .video || message.kind == .gif ? callMedia.generation : 0" in shown
assert "cursor?.shown.kind == .video ? callMedia.generation : 0" in (ios / "Pigeon/StoryViewer.swift").read_text()
assert "if video { close() }" in once and ".privacySensitive()" in once
assert "next.allowsExternalPlayback = false" in once and "UIScreen.capturedDidChangeNotification" in once
assert 'pigeon-memory://video.mp4' in once_actions and "Remembered(data)" in once_actions
assert "calls.$presented" not in observer and "calls.$waiting" not in observer
assert ".callMediaProtection(model.calls)" in (ios / "Pigeon/PigeonApp.swift").read_text()

with tempfile.TemporaryDirectory(prefix="pigeon-call-media-") as directory:
    output = Path(directory)
    # Reuse existing synthetic voice hardware while exposing moviePlayback to the real AVPlayer guard.
    host = (tests / "VoiceRecordHost.swift").read_text()
    host = host.replace("@propertyWrapper struct Published<Value> { var wrappedValue: Value }", "")
    host = host.replace("spokenAudio, voiceChat", "spokenAudio, voiceChat, moviePlayback")
    (output / "VoiceHardware.swift").write_text(host)
    (output / "Actions.swift").write_text("\n".join(["import Foundation", phase, observer,
        (ios / "Pigeon/StoryFlow.swift").read_text().split("/// A successful bridge envelope")[0],
        platform_body("CallMediaPlayback.swift"), voice, story, shown_actions, once_actions, story_actions]))
    subprocess.run([
        compiler, "-swift-version", "5", "-warnings-as-errors", "-D", "CALL_MEDIA_HOST",
        "-module-cache-path", str(output / "modules"),
        str(output / "VoiceHardware.swift"), str(tests / "CallMediaHost.swift"),
        str(ios / "Pigeon/CallMedia.swift"), str(ios / "Pigeon/VoiceRecordState.swift"),
        str(output / "Actions.swift"), str(tests / "CallMediaTests.swift"),
        "-o", str(output / "tests"),
    ], check=True, timeout=60)
    subprocess.run([str(output / "tests"), str(output)], check=True, timeout=25)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([
            compiler, "-frontend", "-parse", "-target", "arm64-apple-ios16.0", "-swift-version", "5", *flags,
            *[str(ios / "Pigeon" / name) for name in [
                "CallMedia.swift", "CallMediaProtection.swift", "CallMediaPlayback.swift",
                "Viewer.swift", "StoryViewer.swift", "Sheets.swift", "Voice.swift",
            ]],
        ], check=True, timeout=30)
    print("Media and voice sources: normal/DEMO syntax parsing passed (no Apple SDK typecheck).")
