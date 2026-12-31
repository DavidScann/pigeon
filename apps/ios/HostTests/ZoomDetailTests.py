#!/usr/bin/env python3
"""Offline synthetic bounds, worker and actual UIKit Scroller-body checks."""
import os
from pathlib import Path
import re
import subprocess
import tempfile

host = Path(__file__).resolve().parent
source = host.parent / "Pigeon"
swiftc = os.environ.get("SWIFTC", "swiftc")
viewer = (source / "Viewer.swift").read_text()
start = viewer.index("    final class Scroller: UIScrollView")
stop = viewer.index("\n    func makeUIView(context:", start)
scroller = viewer[start:stop]
# Linux has no Objective-C selector runtime. Keep method bodies; expose private hooks to tests.
scroller = re.sub(r"#selector\((\w+)\)", r'"\1"', scroller).replace("@objc ", "").replace("private ", "")

# Assert the real platform boundary keeps the tested policy ahead of the only raster allocation.
adapter = (source / "ZoomDetailImageIO.swift").read_text()
assert adapter.index("ZoomDetail.plan(facts") < adapter.index("CGImageSourceCreateThumbnailAtIndex(")
for hook in ["CGImageSourceGetCount(source) == 1", "kCGImageSourceShouldCache: false",
             "kCGImageSourceCreateThumbnailWithTransform: true", "image.bitsPerPixel <= 32",
             "ZoomDetail.sourceBytes", "model.$hidden.sink", "model.$accountBusy.sink"]:
    assert hook in adapter, hook
code = re.sub(r"//[^\n]*", "", adapter)
assert "CGImageSourceCreateImageAtIndex(" not in code and "Data(contentsOf:" not in code
for hook in ["generation = model.accountGeneration", "ZoomDetail.Source(file: file, generation: generation)",
             "message.kind == .image || message.kind == .camera", "active: active",
             "model.isCurrentAccount(generation)", "model.media === media",
             "UIApplication.shared.isProtectedDataAvailable", "scene == .active", "dismantleUIView"]:
    assert hook in viewer, hook

with tempfile.TemporaryDirectory(prefix="pigeon-zoom-detail-") as directory:
    work = Path(directory)
    production = work / "ZoomDetailScroller.swift"
    production.write_text("import Foundation\n" + scroller)
    subprocess.run([swiftc, "-swift-version", "5", "-strict-concurrency=complete", "-warnings-as-errors",
                    "-module-cache-path", str(work / "modules"), str(source / "ZoomDetail.swift"),
                    str(host / "ZoomDetailHost.swift"), str(production), str(host / "ZoomDetailTests.swift"),
                    "-o", str(work / "tests")], check=True, timeout=60)
    subprocess.run([str(work / "tests")], check=True, timeout=20)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([swiftc, "-frontend", "-parse", "-target", "arm64-apple-ios16.0", "-swift-version", "5",
                        *flags, str(source / "Viewer.swift"), *map(str, source.glob("ZoomDetail*.swift"))],
                       check=True, timeout=30)
print("iOS 16 + DEMO Swift syntax passed; ImageIO/UIKit still require Apple SDK validation.")
