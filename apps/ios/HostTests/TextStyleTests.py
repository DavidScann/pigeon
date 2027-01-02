#!/usr/bin/env python3
"""Run production text preparation/cache/slicing on Linux without an Apple SDK or Rust bridge."""
import os
from pathlib import Path
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
ios = tests.parent
compiler = os.environ.get("SWIFTC", "swiftc")
bubbles = (ios / "Pigeon/Bubbles.swift").read_text()
faces = (ios / "Pigeon/Emoticons.swift").read_text()

def between(source, start, end):
    begin = source.index(start)
    return source[begin:source.index(end, begin)]

cache = between(bubbles, "struct BubbleTextInput:", "/// Text with its links, numbers")
persons = between(bubbles, "    static func person(_ id:", "    struct Words: View")
url = between(bubbles, "    private static func url(_ match:", "\n}\n\n// MARK: Pictures")
url = url.replace("private static func url", "static func url").replace("NSTextCheckingResult", "TextCheckingMatch")
places = between(faces, "    private static let signs =", "    @MainActor private static let drawn:")
parts = between(faces, "    enum Part: Sendable", "    /// Assemble prepared pieces")
production = ("import Foundation\n" + cache + "\nenum TextStyle {\n" + persons + url + "\n}\n"
              + "\nenum DrawnFace {\n" + places + parts + "\n}\n")

with tempfile.TemporaryDirectory(prefix=".text-style-", dir=tests) as directory:
    work = Path(directory)
    source = work / "TextPreparation.swift"
    source.write_text(production)
    binary = work / "text-style"
    subprocess.run([compiler, "-swift-version", "5", "-warnings-as-errors", "-module-cache-path", str(work / "modules"),
                    str(source), str(tests / "TextStyleTests.swift"), "-o", str(binary)], check=True, timeout=90)
    subprocess.run([str(binary)], check=True, timeout=30)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", *flags,
                        str(ios / "Pigeon/Bubbles.swift"), str(ios / "Pigeon/Emoticons.swift")], check=True, timeout=30)
    print("Text preparation: production app/demo syntax passed; Apple detector/SwiftUI rendering require the Apple SDK")
