#!/usr/bin/env python3
"""Verify the signed, single-ABI development APKs built from this checkout."""
import argparse
import hashlib
import json
import os
import re
import struct
import subprocess
import zipfile
from pathlib import Path

from build import ROOT, shipped_version, source_identity, version_code


def require(condition, message):
    if not condition:
        raise ValueError(message)


def run(*args):
    return subprocess.check_output(args, text=True, cwd=ROOT)


def sha(data):
    return hashlib.sha256(data).hexdigest()


# The first line of the recorder's table (crates/messenger-protocol/src/lightspeed/shape.rs). A
# library that holds it can write what the server's answers look like, and is never shipped.
RECORDER_HEADING = b"messengpui shape table v1"


def refuse_recorder(metadata, library):
    require("shape_recorder" not in metadata, "A shape-recorder build is not for shipping")
    require(RECORDER_HEADING not in library, "The library holds the shape recorder")


def load_alignments(library, abi):
    """Validate little-endian ELF headers and every loadable segment, directly in the signed APK."""
    expected, wide = {"arm64-v8a": (183, True), "x86_64": (62, True), "armeabi-v7a": (40, False)}[abi]
    require(library[:6] == (b"\x7fELF\x02\x01" if wide else b"\x7fELF\x01\x01"),
            f"Expected a little-endian ELF{64 if wide else 32} library")
    require(struct.unpack_from("<HH", library, 16) == (3, expected), f"Wrong ELF type or machine for {abi}")
    offset = struct.unpack_from("<Q" if wide else "<I", library, 32 if wide else 28)[0]
    size, count = struct.unpack_from("<HH", library, 54 if wide else 42)
    require(size == (56 if wide else 32) and offset + size * count <= len(library), "Invalid program headers")
    result = []
    for index in range(count):
        fields = struct.unpack_from("<IIQQQQQQ" if wide else "<IIIIIIII", library, offset + index * size)
        if wide:
            kind, _, start, vaddr, _, file_size, mem_size, alignment = fields
        else:
            kind, start, vaddr, _, file_size, mem_size, _, alignment = fields
        if kind != 1:
            continue
        require(alignment >= 16384 and alignment & (alignment - 1) == 0 and (start - vaddr) % alignment == 0,
                "Native segment fails 16 KiB alignment")
        require(file_size <= mem_size and start + file_size <= len(library), "Invalid native segment")
        result.append(alignment)
    require(result, "No loadable segments")
    return result


# The certificates of the keys that every release is signed with, by SHA-256: the first one for Android 8,
# which knows no change of keys, and the one that took over from it.
RELEASE_CERTS = {
    "26": "260f03065b01015026e9eb91533e7c514cf0bd13726d5d0b7636797a24342b98",
    "28": "8b55c67f952b35b0081fa27d8e3c092d00bc4a29b102a6caf5e8bec5154fed34",
}


def refuse_other_keys(version, certs):
    """A bare version number is a release, which phones take as an update only from the same keys."""
    require("+" in version or certs == RELEASE_CERTS, "A release must be signed with the release keys")


# What another app can start. Anything added here reads input a stranger wrote.
# Full names, as the renamed package makes aapt2 write them.
EXPORTED = {f"org.messengpui.nativeapp.{name}" for name in ("PigeonIcon", "OutlineIcon", "ShareActivity", "LinkActivity", "SyncRestartReceiver")}


def exported_components(tree):
    """The exported components in `aapt2 dump xmltree` output of a manifest."""
    components, depth = [], None
    for line in tree.splitlines():
        element = re.match(r"( *)E: ([\w-]+)", line)
        if element:
            if element[2] in ("activity", "activity-alias", "service", "receiver", "provider"):
                depth = len(element[1])
                components.append({})
            elif depth is not None and len(element[1]) <= depth:
                depth = None
            continue
        attribute = re.match(r"( *)A: http://schemas\.android\.com/apk/res/android:(\w+)\(\w+\)=(.*)", line)
        # A component's own attributes, not those of its filters.
        if attribute and depth is not None and len(attribute[1]) == depth + 2:
            components[-1][attribute[2]] = attribute[3]
    return {one["name"].split('"')[1] for one in components if one.get("exported") == "true"}


def verify(directory, abi, head, sources, digest):
    metadata = json.loads((directory / abi / "manifest.json").read_text())
    require(metadata["git_head"] == head and metadata["source_sha256"] == digest and metadata["source_files"] == sources,
            "Build source or revision differs from this checkout")
    require(set(metadata["libraries"]) == {abi}, "Unexpected ABI in build manifest")
    apk = directory / abi / "messenger-native.apk"
    data = apk.read_bytes()
    require(metadata["apk"]["sha256"] == sha(data) and metadata["apk"]["bytes"] == len(data), "Stale APK manifest")
    sdk = Path(os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME") or Path.home() / "Android/Sdk")
    tools = sdk / "build-tools" / "35.0.0"
    signed = run(tools / "apksigner", "verify", "--verbose", apk)
    for scheme in (2, 3):
        require(f"Verified using v{scheme} scheme (APK Signature Scheme v{scheme}): true" in signed,
                f"Missing v{scheme} signature")
    certs = {}
    for first, last in (("26", "27"), ("28", "35")):
        shown = run(tools / "apksigner", "verify", "--min-sdk-version", first, "--max-sdk-version", last, "--print-certs", apk)
        found = re.findall(r"^Signer #\d+ certificate SHA-256 digest: ([a-f0-9]{64})$", shown, re.MULTILINE)
        require(len(found) == 1, "Expected a single signer")
        certs[first] = found[0]
    version = shipped_version()
    refuse_other_keys(version, certs)
    require("reused_native" not in metadata, "The library was not built with this APK")
    run(tools / "zipalign", "-c", "-P", "16", "4", apk)
    badging = run(tools / "aapt2", "dump", "badging", apk).splitlines()
    require(badging[0].startswith("package: name='moe.saltcute.pigeon' ") and "compileSdkVersion='35'" in badging[0],
            "Unexpected application or compile SDK")
    require(f" versionCode='{version_code()}' versionName='{version}' " in badging[0], "Unexpected version")
    manifest = run(tools / "aapt2", "dump", "xmltree", "--file", "AndroidManifest.xml", apk)
    require(exported_components(manifest) == EXPORTED, "Unexpected exported component")
    require(":autoVerify" not in manifest, "Links must not be claimed as verified")
    required = ["minSdkVersion:'26'", "targetSdkVersion:'34'", f"native-code: '{abi}'"]
    require(all(line in badging for line in required), "Unexpected Android API or native code")
    with zipfile.ZipFile(apk) as archive:
        names = archive.namelist()
        require(len(names) == len(set(names)) and archive.testzip() is None, "Corrupt ZIP or duplicate entry")
        name = f"lib/{abi}/libmessenger_android.so"
        require([p for p in names if p.startswith("lib/")] == [name], "Unexpected native payload")
        require([p for p in names if p.endswith(".dex")] == ["classes.dex"], "Unexpected DEX payload")
        require(not [p for p in names if p.startswith("assets/")], "Unexpected assets, check for fixtures")
        entry = archive.getinfo(name)
        magic, filename, extra = struct.unpack_from("<4s22xHH", data, entry.header_offset)
        offset = entry.header_offset + 30 + filename + extra
        require(magic == b"PK\x03\x04" and entry.compress_type == zipfile.ZIP_STORED and offset % 16384 == 0,
                "Native payload not stored on a 16 KiB boundary")
        library = archive.read(name)
        require(sha(library) == metadata["libraries"][abi]["sha256"] and len(library) == metadata["libraries"][abi]["bytes"],
                "Native library differs from recorded build")
        refuse_recorder(metadata, library)
        segments = load_alignments(library, abi)
        dex = archive.read("classes.dex")
        require(b"ChatFixtureActivity" not in dex and b"InboxSeed" not in dex, "Test activity in production")
    return dict(path=str(apk.resolve().relative_to(ROOT)), apk_sha256=sha(data), apk_bytes=len(data),
                cert_sha256=certs, version=version, library_sha256=sha(library), dex_sha256=sha(dex), git_head=head,
                source_sha256=digest, signed_zip_alignment=True, library_offset=offset, native_16k=True,
                load_segments=segments, badging=[badging[0], *required])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="Parent of the ABI directories")
    args = parser.parse_args()
    sources, digest = source_identity()
    head = run("git", "rev-parse", "HEAD").strip()
    result = {abi: verify(args.directory, abi, head, sources, digest) for abi in ("arm64-v8a", "x86_64", "armeabi-v7a")}
    for field in ("cert_sha256", "dex_sha256"):
        require(len({json.dumps(check[field]) for check in result.values()}) == 1, f"Different {field} between APKs")
    output = args.directory / "checks.json"
    output.write_text(json.dumps(result, indent=2) + "\n")
    print(f"Verified the {len(result)} signed APKs at {head}. Details in {output}")


if __name__ == "__main__":
    main()
