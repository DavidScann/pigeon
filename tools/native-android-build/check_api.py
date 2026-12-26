#!/usr/bin/env python3
"""Refuse calls that the oldest supported Android lacks, by Android's own table of what came when.

A method that asks for the Android version itself is trusted. One that relies on its caller for that is in CHECKED.
"""
import argparse
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

OLDEST = 26
# Class and method whose callers ask for the version first. Look at every caller before adding one.
CHECKED = {
    ("ChatClips", "picture"), ("ChatClips$1", "start"), ("ChatClips$1", "stop"),
    ("ComposerKeyboard$Newer", "height"), ("GifShelf$Moving", "decode"),
    ("LockGate$Prompt", "show"), ("LockGate$Prompt$1", "LockGate$Prompt$1"), ("PageMotion", "still"),
    ("StickerTray$Animated", "decode"), ("StreetAddresses", "classify"), ("WebChatTools$Animated", "decode"),
    # Lambdas made after the check.
    ("FullScreen", "underNavigation"), ("MediaSends", "large"),
}


def table(path):
    known = {}
    for entry in ElementTree.parse(path).getroot().iter("class"):
        since = int(entry.get("since", "1").split(".")[0])
        members = {m.get("name"): int((m.get("since") or str(since)).split(".")[0])
                   for m in entry if m.tag in ("method", "field")}
        known[entry.get("name")] = since, members, [p.get("name") for p in entry if p.tag in ("extends", "implements")]
    return known


def came(known, owner, member):
    """The first Android with this member of a class or of what it inherits from; None if it is not Android's."""
    if owner not in known:
        return None
    since, members, parents = known[owner]
    if member in members:
        return max(since, members[member])
    inherited = [found for found in (came(known, parent, member) for parent in parents) if found]
    return max(since, min(inherited)) if inherited else None


def newer(code, known):
    """(class, method, what it uses, since when) for each unguarded use in `javap -p -c` output."""
    header = re.compile(r"(?:\w+ )*(?:class|interface) ([\w.$]+)(?:.*? extends ([\w.$]+))?")
    parents = {}
    for line in code.splitlines():
        if (found := header.match(line)) and found[2]:
            parents[found[1].replace(".", "/")] = found[2].replace(".", "/")
    uses, guarded, current, method = [], set(), "", ""
    for line in code.splitlines():
        if found := header.match(line):
            current = found[1].replace(".", "/")
        elif re.match(r"  \S.*;$", line):
            name = re.search(r"([\w.$]+)\(", line)
            method = name[1].split(".")[-1] if name else "static"
            # javac names a lambda after the method that holds it.
            method = re.sub(r"^lambda\$(\w+)\$\d+$", r"\1", method)
            block = current, line
        elif "Build$VERSION.SDK_INT" in line:
            guarded.add(block)
        elif found := re.search(r"// (?:Interface)?(?:Method|Field) (?:([\w/$]+)\.)?\"?([\w$<>]+)\"?:(\S+)", line):
            owner = found[1] or current
            while owner in parents and owner not in known:
                owner = parents[owner]
            since = came(known, owner, found[2] + (found[3] if found[3].startswith("(") else ""))
            uses.append((block, method, f"{owner}.{found[2]}", since))
        elif (found := re.search(r"// class ([\w/$]+)$", line)) and found[1] in known:
            uses.append((block, method, found[1], known[found[1]][0]))
    require = {(block[0].split("/")[-1], method, use, since) for block, method, use, since in uses
               if since and since > OLDEST and block not in guarded}
    return sorted(one for one in require if one[:2] not in CHECKED)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("classes", type=Path, help="The build/classes folder of a build")
    args = parser.parse_args()
    sdk = Path(os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME") or Path.home() / "Android/Sdk")
    files = sorted(map(str, args.classes.rglob("*.class")))
    if not files:
        sys.exit(f"No classes in {args.classes}")
    code = subprocess.check_output(["javap", "-p", "-c", "-cp", str(args.classes), *files], text=True)
    found = newer(code, table(sdk / "platforms/android-35/data/api-versions.xml"))
    for owner, method, use, since in found:
        print(f"{owner}.{method} uses {use}, new in API {since}, without asking for the version")
    if found:
        sys.exit(1)
    print(f"No unguarded call newer than API {OLDEST} in {len(files)} classes")


if __name__ == "__main__":
    main()
