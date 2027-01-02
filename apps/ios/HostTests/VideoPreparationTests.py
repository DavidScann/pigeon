#!/usr/bin/env python3
"""Offline video regressions; --require-apple also requires real AVFoundation encode/decode.

CI: python3 apps/ios/HostTests/VideoPreparationTests.py --require-apple
Requires macOS 13+, Xcode command-line tools and H.264/AAC/HEVC Main10 encoders.
No account, network, signing, simulator, device, audio playback or private media is used.
"""
import argparse
import os
from pathlib import Path
import platform
import subprocess
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--require-apple", action="store_true")
args = parser.parse_args()
apple = platform.system() == "Darwin"
if args.require_apple and not apple:
    parser.error("--require-apple needs a local macOS host with Xcode command-line tools and HEVC Main10 encoding")

host = Path(__file__).resolve().parent
source = host.parent / "Pigeon"
compiler = os.environ.get("SWIFTC", "swiftc")
subprocess.run(["bash", str(host / "VideoPreparationTests.sh")], check=True)
for defines in [[], ["-D", "DEMO"]]:
    subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", "-target", "arm64-apple-ios16.0",
                    *defines, *map(str, sorted(source.glob("VideoPreparation*.swift"))), str(source / "Media.swift"),
                    str(host / "VideoPreparationAppleTests.swift")], check=True)
with tempfile.TemporaryDirectory(prefix="pigeon-video-fixtures-") as temporary:
    work = Path(temporary)
    flags = [compiler, "-swift-version", "5", "-O", "-strict-concurrency=complete", "-warnings-as-errors",
             "-module-cache-path", str(work / "modules")]
    if apple:
        sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
        flags += ["-D", "VIDEO_FIXTURES", "-sdk", sdk, "-target", platform.machine() + "-apple-macosx13.0"]
    media = (source / "Media.swift").read_text()
    start = media.index("    static func video(_ source:")
    end = media.index("    static func frame(_ file:", start)
    method = work / "ProductionMakerVideo.swift"
    method.write_text("import Foundation\nextension Maker {\n" + media[start:end] + "\n}\n")
    common = [source / "VideoPreparation.swift", method, host / "VideoPreparationMakerHost.swift"]
    if apple:
        files = [*common, source / "VideoPreparationMetadata.swift", source / "VideoPreparationExport.swift",
                 host / "VideoPreparationAppleTests.swift"]
    else:
        files = [*common, host / "VideoPreparationMakerTests.swift"]
    binary = work / "video-tests"
    subprocess.run([*flags, *map(str, files), "-o", str(binary)], check=True)
    subprocess.run([str(binary)], check=True, timeout=600 if apple else 60, env={**os.environ, "NSUnbufferedIO": "YES"})
    if not apple:
        print("Video: real MOV/HEVC/HDR encode/decode requires macOS; Apple fixtures were not run on this Linux host.", flush=True)
