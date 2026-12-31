#!/usr/bin/env python3
"""Compile the production draft, lifecycle policy and native controller against synthetic hosts."""
import os
from pathlib import Path
import re
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
ios = tests.parent
compiler = os.environ.get("SWIFTC", "swiftc")
native = (ios / "Pigeon/ReceivedContactEditor.swift").read_text()
# Only Apple imports are omitted; the actual contact mapping, delegate, lifecycle
# observers, teardown, SwiftUI adapter and model guards compile and execute.
controller = re.sub(r"^import (Contacts|ContactsUI|SwiftUI|UIKit)\n", "", native, flags=re.MULTILINE)
# Synthetic notifications already run on MainActor. Linux Foundation's main operation
# queue can deadlock while a synchronous test posts; inline delivery has the same order.
controller = controller.replace("queue: .main", "queue: nil")

# Any app-owned address-book access would be outside this feature's explicit-editor contract.
forbidden = r"\b(CNContactStore|CNSaveRequest|requestAccess|enumerateContacts|unifiedContacts|unifiedContact)\b"
for name in ["ReceivedContact.swift", "ReceivedContactEditor.swift"]:
    if re.search(forbidden, (ios / "Pigeon" / name).read_text()):
        raise AssertionError(f"{name} must not fetch, request permission or write contacts")

with tempfile.TemporaryDirectory(prefix="pigeon-received-contact-") as directory:
    output = Path(directory)
    extracted = output / "ReceivedContactController.swift"
    extracted.write_text("import Foundation\n" + controller)
    subprocess.run([
        compiler, "-swift-version", "5", "-strict-concurrency=complete", "-warnings-as-errors",
        "-module-cache-path", str(output / "modules"),
        str(ios / "Pigeon/ReceivedContact.swift"), str(tests / "ReceivedContactHost.swift"),
        str(extracted), str(tests / "ReceivedContactTests.swift"), "-o", str(output / "tests"),
    ], check=True, timeout=60)
    subprocess.run([str(output / "tests")], check=True, timeout=15)
    for defines in [[], ["-D", "DEMO"]]:
        subprocess.run([
            compiler, "-frontend", "-parse", "-swift-version", "5",
            "-target", "arm64-apple-ios16.0", *defines,
            *[str(ios / "Pigeon" / name) for name in [
                "ReceivedContact.swift", "ReceivedContactEditor.swift", "Bubbles.swift",
            ]],
        ], check=True, timeout=30)
print("ReceivedContact: iOS 16 app/demo syntax and explicit-editor contact-access contract passed")
