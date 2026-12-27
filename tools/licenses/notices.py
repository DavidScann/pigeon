#!/usr/bin/env python3
"""Writes THIRD-PARTY-NOTICES.txt, for the phones and in apps/desktop: the copyright notices and licences of
everything by others in the app.

    python3 tools/licenses/notices.py [--check]

Reads the Rust packages of all three Android builds and of the Linux one from Cargo's local copies, offline. With
--check nothing is written, and a file that is out of date ends it with an error.
"""
import argparse
import html
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = ROOT / "apps/desktop"
# The folder with the workspace and the notices, the package that is the app, and what it is built for.
APPS = (
    (ROOT, "messenger-android", ("aarch64-linux-android", "armv7-linux-androideabi", "x86_64-linux-android")),
    (DESKTOP, "pigeon-desktop", ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")),
)
OUT = "THIRD-PARTY-NOTICES.txt"
NAMES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")
# Packages published without the text of their licence: their authors, and a package with the same licence's text.
ACCESSKIT, LYON, XIM = "Copyright (c) the AccessKit contributors", "Copyright (c) 2013 Nicolas Silva", "Copyright (c) Riey"
DLOPEN = "Copyright (c) 2017 Szymon Wieloch, (c) 2019 Ahmed Masud, (c) 2022 OpenByte"
PATHFINDER, PROFILING = "Copyright (c) 2010 The Rust Project Developers", "Copyright (c) Philip Degarmo and contributors"
MISSING = {
    **dict.fromkeys(["is", "str0m-proto", "str0m-rust-crypto"], "Copyright (c) Martin Algesten and the str0m contributors"),
    "cesu8": "Copyright (c) Eric Kidd and contributors", "jni-sys-macros": "Copyright (c) the jni-rs contributors",
    "accesskit": ACCESSKIT, "accesskit_atspi_common": ACCESSKIT, "accesskit_consumer": ACCESSKIT, "accesskit_unix": ACCESSKIT,
    "dlopen2": DLOPEN, "dlopen2_derive": DLOPEN, "lyon_geom": LYON, "lyon_path": LYON, "svg_fmt": "Copyright (c) Nicolas Silva",
    "harfrust": "Copyright (c) HarfBuzz developers, (c) 2020 Yevhenii Reizner",
    "pathfinder_geometry": PATHFINDER, "pathfinder_simd": PATHFINDER, "profiling": PROFILING, "profiling-procmacros": PROFILING,
    "seahash": "Copyright (c) ticki, Tom Almeida and contributors", "spirv": "Copyright (c) Lei Zhang and the rspirv contributors",
    "taffy": "Copyright (c) Alice Cecile, Johnathan Kelley and contributors", "zed-xim-ctext": XIM, "zed-xim-parser": XIM,
}
INTRO = """Pigeon contains the work of other people. Their notices and licences follow. Pigeon itself is under the
GNU Affero General Public License; see LICENSE and LICENSING.md.

Made by tools/licenses/notices.py; do not edit.
"""


def output(*args, folder=ROOT):
    return subprocess.run(args, cwd=folder, check=True, capture_output=True, text=True).stdout


def packages(root, app, targets):
    """(name, version, licence, folder) of every package by others that is built into the app."""
    found = {}
    for target in targets:
        used = {tuple(line.split()[:2]) for line in output(
            "cargo", "tree", "--offline", "--locked", "-p", app, "--target", target,
            "-e", "normal", "--prefix", "none", "-f", "{p}", folder=root).splitlines() if line}
        known = json.loads(output("cargo", "metadata", "--offline", "--locked", "--format-version", "1",
                                  "--filter-platform", target, folder=root))["packages"]
        for package in known:
            if package["source"] and (package["name"], "v" + package["version"]) in used:
                found[package["name"], package["version"]] = package["license"], Path(package["manifest_path"]).parent
    return [(*key, *found[key]) for key in sorted(found)]


def clean(text):
    return "\n".join(line.rstrip() for line in text.replace("\r\n", "\n").replace("\f", "").strip("\n").split("\n"))


def add(texts, text, user):
    """Files the text under its user, once for all who have the same one but for the spacing."""
    texts.setdefault(" ".join(text.split()), (clean(text), []))[1].append(user)


def section(title, text):
    return "\n" + "=" * 100 + "\n" + title + "\n" + "=" * 100 + "\n\n" + clean(text) + "\n"


def made(root, app, targets):
    others = packages(root, app, targets)
    texts, bare = {}, []
    for name, version, licence, folder in others:
        files = sorted(p for p in folder.iterdir() if p.is_file() and p.name.upper().startswith(NAMES))
        files += sorted((folder / "LICENSES").glob("*.txt"))
        if not files and name not in MISSING:
            raise SystemExit(f"{name} {version} has no licence file; add it to MISSING after looking it up")
        if not files:
            bare.append(f"{name} {version} ({licence}): {MISSING[name]}")
        for file in files:
            add(texts, file.read_text(encoding="utf-8", errors="replace"), f"{name} {version}")
    folder = next(p for name, _, _, p in others if name == "unicode-ident")
    unicode_ = (folder / "LICENSE-UNICODE").read_text()
    sysroot = Path(output("rustc", "--print", "sysroot").strip())
    rust = (sysroot / "share/doc/rust/COPYRIGHT-library.html")
    if not rust.is_file():
        rust = sysroot / "share/doc/COPYRIGHT-library.html"
    own, *used = rust.read_text().split("<h3>📦 ")
    for package in used:
        # What the library itself is made with, its tests included. Rust does not say which of them end up in an app.
        for text in re.findall(r"(?s)<pre>(.*?)</pre>", package):
            add(texts, html.unescape(text), "Rust's library: " + package.split("<", 1)[0])
    library = html.unescape(re.sub(r"<[^>]+>", "", re.sub(r"(?s)<(style|head)>.*?</\1>", "", own)))
    parts = [INTRO, "\nRust packages:\n\n"]
    parts += [f"  {name} {version}  ({licence})\n" for name, version, licence, _ in others]
    parts.append("\nWithout a licence file of their own, used under the MIT or Apache License 2.0 below:\n\n")
    parts += [f"  {line}\n" for line in bare]
    parts.append(section("Emoji list and names (emoji-test.txt and CLDR annotations)\n"
                         "Copyright © 1991-2025 Unicode, Inc.", unicode_))
    parts.append(section("WhatsApp word tables from whatsmeow, copyright Tulir Asokan and contributors",
                         (ROOT / "crates/messenger-e2ee/LICENSE-MPL-2.0").read_text()))
    parts.append(section("Recovery with a PIN, written by following bytemare/opaque",
                         (ROOT / "crates/messenger-history/LICENSE-MIT-opaque").read_text()))
    if root == DESKTOP:
        parts.append(section("Icons from Lucide", (DESKTOP / "assets/icons/LICENSE-ISC-lucide").read_text()))
    for name, _, _, folder in others:
        if name == "opusic-sys":
            parts.append(section("The Opus codec", (folder / "opus/COPYING").read_text(encoding="utf-8")))
    for text, users in sorted(texts.values(), key=lambda one: one[1]):
        parts.append(section("Used by " + ", ".join(dict.fromkeys(users)), text))
    parts.append(section("The Rust standard library", re.sub(r"\n\s*\n+", "\n\n", re.sub(r"(?m)^[ \t]+", "", library))))
    return "".join(parts)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    check = parser.parse_args().check
    for root, app, targets in APPS:
        file = root / OUT
        if not check:
            file.write_text(made(root, app, targets))
            continue
        listed = {tuple(line.split()[:2]) for line in file.read_text().split("\nWithout a licence")[0].splitlines()
                  if line.startswith("  ")}
        if listed != {(name, version) for name, version, _, _ in packages(root, app, targets)}:
            sys.exit(f"{file.relative_to(ROOT)} does not list the packages in use; run tools/licenses/notices.py")
        print(f"{file.relative_to(ROOT)} lists all {len(listed)} packages")


if __name__ == "__main__":
    main()
