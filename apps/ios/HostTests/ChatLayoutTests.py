#!/usr/bin/env python3
"""Check the production composer geometry on Linux without an Apple SDK or device."""
import os
from pathlib import Path
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
ios = tests.parent
compiler = os.environ.get("SWIFTC", "swiftc")
source = (ios / "Pigeon/Composer.swift").read_text()
metrics = source[source.index("struct ChatComposerMetrics {"):source.index("\nprivate struct ComposerBarLayout:")]

with tempfile.TemporaryDirectory(prefix=".chat-layout-", dir=tests) as directory:
    work = Path(directory)
    production = work / "ChatComposerMetrics.swift"
    production.write_text("import Foundation\n" + metrics)
    executable = work / "chat-layout"
    subprocess.run([compiler, "-swift-version", "5", "-warnings-as-errors", "-module-cache-path", str(work / "modules"),
                    str(production), str(tests / "ChatLayoutTests.swift"), "-o", str(executable)], check=True, timeout=60)
    subprocess.run([str(executable)], check=True, timeout=15)
    views = ["ChatView", "Composer", "MessageBox", "Bubbles", "Sheets", "LinkDraftView", "QuoteThumbnail",
             "VoiceRecordBar", "VoiceRecordButton", "Voice"]
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", *flags,
                        *[str(ios / "Pigeon" / (view + ".swift")) for view in views]], check=True, timeout=30)
    print("Conversation UI Swift 5 syntax passed (normal and DEMO; no Apple SDK typecheck)")
