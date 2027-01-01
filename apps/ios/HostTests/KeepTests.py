#!/usr/bin/env python3
"""Offline production Keep and Draft checks with synthetic file failures."""
import os
from pathlib import Path
import subprocess
import tempfile

ios = Path(__file__).resolve().parent.parent
compiler = os.environ.get("SWIFTC", "swiftc")
with tempfile.TemporaryDirectory(prefix=".keep-", dir=ios / "HostTests") as temporary:
    work = Path(temporary)
    keep = (ios / "Pigeon/Keep.swift").read_text().split("/// Choices for the whole app.")[0]
    composer = (ios / "Pigeon/Composer.swift").read_text()
    draft = composer[composer.index("@MainActor final class Draft:"):composer.index("/// How a held emoji")]
    reply = (ios / "Pigeon/AttachmentReply.swift").read_text().split("extension Outbox.Item")[0]
    production = work / "Production.swift"
    production.write_text(keep.replace("import SwiftUI", "import Foundation") + reply + draft)
    binary = work / "keep-tests"
    subprocess.run([compiler, "-swift-version", "5", "-strict-concurrency=complete", "-warnings-as-errors",
                    "-module-cache-path", str(work / "modules"), str(production),
                    str(ios / "Pigeon/AutoSave.swift"), str(ios / "HostTests/KeepTests.swift"),
                    "-o", str(binary)], check=True, timeout=90)
    subprocess.run([str(binary), str(work)], check=True, timeout=30)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", *flags,
                        *[str(ios / "Pigeon" / name) for name in
                          ["Keep.swift", "KeepWarning.swift", "Composer.swift"]]], check=True, timeout=30)
    print("Keep and composer Swift syntax passed (normal and DEMO; no Apple SDK typecheck)", flush=True)
