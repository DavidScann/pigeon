#!/usr/bin/env python3
"""Execute production music audio/session/resource-loader bodies with synthetic platform objects."""
import os
from pathlib import Path
import subprocess
import tempfile

tests = Path(__file__).resolve().parent
sources = tests.parent / "Pigeon"
compiler = os.environ.get("SWIFTC", "swiftc")
audio = (sources / "SongAudio.swift").read_text()
for name in ("AVFoundation", "UIKit", "UniformTypeIdentifiers"):
    audio = audio.replace(f"import {name}\n", "")
# The host delegate is explicitly MainActor; iOS's imported delegate needs this compatibility annotation.
audio = audio.replace("@preconcurrency AVAssetResourceLoaderDelegate", "AVAssetResourceLoaderDelegate")
with tempfile.TemporaryDirectory(prefix=".song-audio-", dir=tests) as directory:
    output = Path(directory)
    production = output / "SongAudio.swift"
    production.write_text("import Foundation\n" + audio)
    subprocess.run([
        compiler, "-swift-version", "5", "-warnings-as-errors", "-module-cache-path", str(output / "modules"),
        str(tests / "VoiceRecordHost.swift"), str(tests / "SongAudioHost.swift"),
        *[str(sources / name) for name in ("StoryData.swift", "SongData.swift", "NoteFlow.swift", "SongFlow.swift", "SongPieces.swift")],
        str(production), str(tests / "SongAudioTests.swift"), "-o", str(output / "song-audio-tests"),
    ], check=True, timeout=60)
    subprocess.run([str(output / "song-audio-tests")], check=True, timeout=20)
