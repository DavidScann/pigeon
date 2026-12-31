#!/usr/bin/env python3
"""Run recording policy and the real Recorder with synthetic audio/session objects; no device or account."""
import os
from pathlib import Path
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
ios = tests.parent
compiler = os.environ.get("SWIFTC", "swiftc")
source = (ios / "Pigeon/Voice.swift").read_text()
timeline = source[source.index("enum VoiceTimeline {"):source.index("/// Plays one voice message")]
recorder = source[source.index("@MainActor final class Recorder:"):source.index("/// The bars of a sound")]
# Linux has no Objective-C runtime. Keep the production observers, dropping annotations and exposing
# lifecycle methods for direct event-order tests alongside the actual NotificationCenter deliveries.
recorder = recorder.replace("@objc private func ", "func ")
# Linux Foundation's OperationQueue.main can deadlock when a main-actor async test posts synchronously.
# These synthetic events already run on MainActor; deliver them inline while retaining the real observers.
recorder = recorder.replace("queue: .main", "queue: nil")

with tempfile.TemporaryDirectory(prefix=".voice-tests-", dir=tests) as directory:
    output = Path(directory)
    extracted = output / "Recorder.swift"
    extracted.write_text("import Foundation\n\n" + timeline + recorder)
    subprocess.run([
        compiler, "-swift-version", "5", "-warnings-as-errors", "-module-cache-path", str(output / "modules"),
        str(ios / "Pigeon/VoiceRecordState.swift"), str(tests / "VoiceRecordHost.swift"), str(extracted),
        str(tests / "VoiceRecordTests.swift"), "-o", str(output / "voice-record-tests"),
    ], check=True, timeout=60)
    subprocess.run([str(output / "voice-record-tests"), str(output)], check=True, timeout=15)
    subprocess.run([
        compiler, "-frontend", "-parse", "-swift-version", "5",
        *[str(ios / "Pigeon" / name) for name in [
            "Voice.swift", "VoiceRecordState.swift", "VoiceRecordButton.swift", "VoiceRecordBar.swift", "Composer.swift",
        ]],
    ], check=True, timeout=30)
