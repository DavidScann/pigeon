#!/usr/bin/env python3
"""Run production voice playback and bubble intents with synthetic AV, view and account objects."""
import os
from pathlib import Path
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
ios = tests.parent
compiler = os.environ.get("SWIFTC", "swiftc")
source = (ios / "Pigeon/Voice.swift").read_text()
playback = source[source.index("enum VoiceTimeline {"):source.index("/// Owns the microphone")]
bubble = source[source.index("struct VoiceBubble: View {"):]
allowed = bubble[bubble.index("    private var allowed: Bool {"):bubble.index("    var body: some View {")]
actions = bubble[bubble.index("    private func toggle() {"):].rsplit("\n}", 1)[0]
# Compile the actual snapshot predicate and user-action bodies too, not copies of their policy.
bubble_actions = (allowed + actions).replace("    private ", "    ")

# Linux cannot execute SwiftUI; verify that its relevant lifecycle callbacks invalidate these tested intents.
for hook in [
    ".onDisappear { visible = false; cancelRequest() }",
    ".onChange(of: model.accountGeneration)", ".onReceive(model.$accountBusy)",
    ".onReceive(model.$hidden)", ".onChange(of: model.way)", ".onChange(of: model.tab)",
    ".onReceive(model.calls.$current)", "UIApplication.willResignActiveNotification",
    ".disabled(playback.loading || !allowed)",
]:
    assert hook in bubble, hook
bars = source[source.index("struct Bars: View {"):source.index("struct VoiceBubble: View {")]
for hook in [".accessibilityAdjustableAction", ".accessibilityValue(VoiceTimeline.value", ".accessibilityHidden(seek == nil)"]:
    assert hook in bars, hook
review = (ios / "Pigeon/VoiceRecordBar.swift").read_text()
assert 'duration: recorder.seconds, accessibilityName: "Recording playback position"' in review
assert '!model.calls.active' in review

with tempfile.TemporaryDirectory(prefix=".voice-playback-", dir=tests) as directory:
    output = Path(directory)
    production = output / "VoicePlayback.swift"
    production.write_text("import Foundation\n" + playback + "\n@MainActor extension VoiceBubble {\n" + bubble_actions + "\n}\n")
    subprocess.run([
        compiler, "-swift-version", "5", "-warnings-as-errors", "-module-cache-path", str(output / "modules"),
        str(tests / "VoiceRecordHost.swift"), str(tests / "VoicePlaybackHost.swift"), str(production),
        str(tests / "VoicePlaybackTests.swift"), "-o", str(output / "voice-playback-tests"),
    ], check=True, timeout=60)
    subprocess.run([str(output / "voice-playback-tests"), str(output)], check=True, timeout=20)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([
            compiler, "-frontend", "-parse", "-swift-version", "5", *flags,
            str(ios / "Pigeon/Voice.swift"), str(ios / "Pigeon/VoiceRecordBar.swift"),
        ], check=True, timeout=30)
