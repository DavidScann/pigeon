#!/usr/bin/env python3
"""Offline Swift 5 production batch tests; all generated files stay under this checkout."""
import os
from pathlib import Path
import subprocess
import tempfile

ios = Path(__file__).resolve().parent.parent
compiler = os.environ.get("SWIFTC", "swiftc")
with tempfile.TemporaryDirectory(prefix=".photo-batch-", dir=ios / "HostTests") as output:
    output = Path(output)
    def snapshot(path):
        copied = output / path.name
        copied.write_bytes(path.read_bytes())
        return copied
    sheets = (ios / "Pigeon/Sheets.swift").read_text()
    sheet = sheets[sheets.index("struct SendFiles:"):sheets.index("// MARK: Forwarding")]
    method = sheet[sheet.index("    private func send() {"):].rsplit("\n}", 1)[0]
    assert ".onDisappear { sending?.cancel() }" in sheet
    assert 'Button("Cancel") { sending?.cancel(); done(); dismiss() }' in sheet
    production = output / "PhotoBatchSheet.swift"
    production.write_text("import Foundation\n@MainActor extension PhotoBatchSheet {\n" +
                          method.replace("private func send()", "func send()", 1) + "\n}\n")
    cache = ["-module-cache-path", str(output / "cache")]
    subprocess.run([compiler, "-swift-version", "5", "-emit-module", "-emit-library", "-module-name", "SwiftUI",
                    *cache, str(ios / "HostTests/AttachmentReplySwiftUIHost.swift"),
                    "-o", str(output / "libSwiftUI.so")], check=True, cwd=output)
    # Other agents share Outbox.swift. Compile one stable production snapshot rather than racing an edit.
    sources = [snapshot(ios / "Pigeon" / name) for name in
               ["LinkDraft.swift", "ForwardDelivery.swift", "PendingAction.swift", "Outbox.swift", "PhotoBatch.swift", "AttachmentReply.swift"]]
    subprocess.run([compiler, "-swift-version", "5", "-warnings-as-errors", "-I", str(output), "-L", str(output),
                    "-lSwiftUI", "-Xlinker", "-rpath", "-Xlinker", str(output), *cache,
                    *map(str, sources), str(snapshot(ios / "HostTests/PhotoBatchHost.swift")), str(production),
                    str(snapshot(ios / "HostTests/PhotoBatchTests.swift")), "-o", str(output / "tests")], check=True)
    subprocess.run([str(output / "tests"), str(output)], check=True, cwd=output)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", *flags,
                        *map(str, sources), str(ios / "Pigeon/Sheets.swift")], check=True)
