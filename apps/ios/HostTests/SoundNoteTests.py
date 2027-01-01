#!/usr/bin/env python3
"""Offline policy/routing checks, plus real AVFoundation fixtures on a macOS host.

On macOS 13+: SWIFTC="$(xcrun --find swiftc)" python3 apps/ios/HostTests/SoundNoteTests.py --require-apple
No account, network, device, simulator, audio playback or audio-session activation is used.
"""
import argparse
import os
from pathlib import Path
import platform
import subprocess
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--require-apple", action="store_true", help="fail instead of skipping the real AVFoundation conversion suite")
args = parser.parse_args()
if args.require_apple and platform.system() != "Darwin":
    parser.error("--require-apple needs a local macOS host with the Apple Swift compiler")

ios = Path(__file__).resolve().parent.parent
source = ios / "Pigeon"
host = ios / "HostTests"
compiler = os.environ.get("SWIFTC", "swiftc")
with tempfile.TemporaryDirectory(prefix="pigeon-sound-note-") as temporary:
    work = Path(temporary)
    flags = [compiler, "-swift-version", "5", "-O", "-strict-concurrency=complete", "-warnings-as-errors",
             "-module-cache-path", str(work / "modules")]
    if platform.system() == "Darwin":
        sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
        flags += ["-sdk", sdk, "-target", platform.machine() + "-apple-macosx13.0"]

    def suite(name, files, extra=()):
        binary = work / name
        subprocess.run([*flags, *extra, *map(str, files), "-o", str(binary)], check=True)
        subprocess.run([str(binary)], check=True)

    suite("policy", [source / "SoundNote.swift", host / "SoundNoteTests.swift"])
    media = (source / "Media.swift").read_text()
    start = media.index("    @MainActor static func file(_ source:")
    method = media[start:media.index("\n}", start)]
    production = work / "ProductionMaker.swift"
    production.write_text("import Foundation\nextension Maker {\n" + method + "\n}\n")
    common = [source / "SoundNote.swift", *sorted(source.glob("FilePrivacy*.swift")),
              production, host / "FilePrivacyMakerHost.swift"]
    suite("maker", [*common, host / "SoundNoteMakerTests.swift"])
    sdk_flags = []
    if platform.system() == "Darwin":
        sdk_flags = ["-sdk", subprocess.check_output(["xcrun", "--sdk", "iphoneos", "--show-sdk-path"], text=True).strip()]
    for defines in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", "-target", "arm64-apple-ios16.0",
                        *sdk_flags, *defines, *map(str, sorted(source.glob("SoundNote*.swift"))), str(source / "Media.swift"),
                        str(host / "SoundNoteAudioTests.swift")], check=True)
    print("SoundNote: normal/DEMO iOS 16 syntax passed (syntax alone does not typecheck Apple APIs)", flush=True)
    if platform.system() == "Darwin":
        suite("apple-audio", [*common, source / "SoundNoteExport.swift", host / "SoundNoteAudioTests.swift"],
              ["-D", "SOUND_NOTE_APPLE_TESTS"])
    else:
        print("SoundNote: real AAC conversion, decoder/player file metadata and output cleanup fixtures require macOS; skipped on this host.", flush=True)
