"""Stage a portable x64 folder from the MinGW release and the Windows GStreamer SDK."""

import re
import shutil
import subprocess
import sys
from pathlib import Path

desktop = Path(__file__).resolve().parents[1]
# WASAPI for speakers and microphones, Media Foundation for cameras. Include
# software codecs so MP4s and calls work without optional codec packs or a GPU.
plugins = """
app coreelements playback typefindfunctions autodetect
audioconvert audioresample audioparsers volume wasapi2 webrtcdsp
mediafoundation videoconvertscale videofilter videorate videoparsersbad
isomp4 matroska libav openh264 jpeg png ogg opus wavparse id3demux
""".split()
test_plugins = ["audiotestsrc", "videotestsrc", "rawparse"]

if sys.argv[1] == "--sdk":
    # MinGW links against DLL import libraries. Discard the much larger static
    # archives and unused plugins with the temporary installation.
    source, sdk = map(Path, sys.argv[2:])
    sdk.mkdir()
    for folder in ["include", "lib/pkgconfig", "share/licenses"]:
        shutil.copytree(source / folder, sdk / folder)
    (sdk / "bin").mkdir()
    for pattern in ["lib/*.dll.a", "bin/*.dll"]:
        for path in source.glob(pattern):
            shutil.copy(path, sdk / path.relative_to(source))
    modules = Path("lib/gstreamer-1.0")
    (sdk / modules).mkdir()
    for name in plugins + test_plugins:
        shutil.copy(source / modules / f"libgst{name}.dll", sdk / modules)
    sys.exit(0)

exe, loader, sdk, dest = map(Path, sys.argv[1:5])
if sys.argv[5] in {"test", "demo"}:
    plugins.extend(test_plugins)

dest.mkdir(parents=True, exist_ok=False)
modules = dest / "lib" / "gstreamer-1.0"
modules.mkdir(parents=True)
shutil.copyfile(exe, dest / "Pigeon.exe")
shutil.copyfile(loader, dest / "WebView2Loader.dll")
shutil.copy(desktop.parents[1] / "LICENSE", dest)
shutil.copy(desktop / "THIRD-PARTY-NOTICES.txt", dest)
shutil.copytree(sdk / "share" / "licenses", dest / "licenses" / "gstreamer")
for plugin in plugins:
    shutil.copy(sdk / "lib" / "gstreamer-1.0" / f"libgst{plugin}.dll", modules)

# Only ship the DLLs imported by these plugins and the executable, recursively.
available = {p.name.lower(): p for p in (sdk / "bin").glob("*.dll")}
pending = [dest / "Pigeon.exe", *modules.glob("*.dll")]
while pending:
    binary = pending.pop()
    imports = subprocess.check_output(["x86_64-w64-mingw32-objdump", "-p", binary])
    for name in re.findall(rb"DLL Name: (\S+)", imports):
        dll = available.pop(name.decode().lower(), None)
        if dll:
            pending.append(Path(shutil.copy(dll, dest)))
