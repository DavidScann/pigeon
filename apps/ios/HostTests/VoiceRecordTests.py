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
recorder = source[source.index("@MainActor final class Recorder:"):source.index("/// The bars of a sound")]
# Linux has no Objective-C runtime. Omit observer installation, and call each same lifecycle body directly.
begin = recorder.index("    override init() {")
end = recorder.index("    deinit {", begin)
recorder = recorder[:begin] + "    override init() { super.init() }\n\n" + recorder[end:]
recorder = recorder.replace("@objc private func ", "func ")

with tempfile.TemporaryDirectory(prefix=".voice-tests-", dir=tests) as directory:
    output = Path(directory)
    extracted = output / "Recorder.swift"
    extracted.write_text("import Foundation\n\n" + recorder)
    subprocess.run([
        compiler, "-swift-version", "5", "-warnings-as-errors", "-module-cache-path", str(output / "modules"),
        str(ios / "Pigeon/VoiceRecordState.swift"), str(tests / "VoiceRecordHost.swift"), str(extracted),
        str(tests / "VoiceRecordTests.swift"), "-o", str(output / "voice-record-tests"),
    ], check=True)
    subprocess.run([str(output / "voice-record-tests"), str(output)], check=True)
    subprocess.run([
        compiler, "-frontend", "-parse", "-swift-version", "5",
        *[str(ios / "Pigeon" / name) for name in [
            "Voice.swift", "VoiceRecordState.swift", "VoiceRecordButton.swift", "VoiceRecordBar.swift", "Composer.swift",
        ]],
    ], check=True)
