#!/usr/bin/env python3
"""Build a separate, offline Inbox test APK from one local production build.

From the repository root, with the production build tools and debug key present,
run this command with a fresh output directory outside the production tree.

    python3 apps/android-native/tests/build_inbox_demo.py --production artifacts/native-android-b19 --output artifacts/native-android-b20/checks/delivery/component/demo

The result is OUTPUT/inbox-demo.apk. Choose Chats → Open local inbox and enter
demo. The first thread is Riverside Night Market. On builds with message search,
coffee returns 50 + 8 messages and lantern opens a history of 50 + 11 messages.
Add --packets for the separate Packet test package. It starts empty. Use Apply
partial packet, Retry full packet and Replay packet in order. Open Chats → Open
local inbox → 7 → Open at any time to inspect the result. Search for lighthouse
or picnic. Each launcher preserves its own inbox across restarts and updates.
Use --chat for the signed-in layout with a synthetic database, a sender that
always refuses and no network. Its permissions are for data saver, app lock, one
made-up notification that a bubble can come from, and reading the emulator's own
gallery in the attach sheet. It accepts a single-ABI production build.
The Menu tab under its chat list leads to Message requests, Archive, Spam and
Settings, with made-up values; Dark mode works there, and Log out only asks and
writes a log line.
Use --updates for a separate Update test. Apply the same packet while reading
the production inbox. The controls are compiled into the test launcher only.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[3]
TESTS = ROOT / "apps/android-native/tests"
JAVA = "org.messengpui.nativeapp"
PRODUCTION = "moe.saltcute.pigeon"
ABIS = ("arm64-v8a", "x86_64")


# App lock's check, the made-up notice that bubbles need, and the emulator's own gallery for the attach sheet.
# Never the network.
CHAT_PERMISSIONS = ("android.permission.ACCESS_NETWORK_STATE", "android.permission.POST_NOTIFICATIONS",
        "android.permission.ACCESS_COARSE_LOCATION", "android.permission.ACCESS_FINE_LOCATION",
        "android.permission.USE_BIOMETRIC", "android.permission.READ_EXTERNAL_STORAGE",
        "android.permission.READ_MEDIA_IMAGES", "android.permission.READ_MEDIA_VIDEO",
        "android.permission.READ_MEDIA_VISUAL_USER_SELECTED")


def demo_manifest(package, label, launcher):
    theme = "SessionTheme" if launcher == "ChatFixtureActivity" else "AppTheme"
    # The chat fixture can try the viewer's Share; the authority follows the package.
    provider = "" if launcher != "ChatFixtureActivity" else f"""
        <provider android:name="{JAVA}.SharedFileProvider" android:authorities="{package}.share"
            android:exported="false" android:grantUriPermissions="true"/>
        <activity android:name="{JAVA}.LinkActivity" android:exported="true" android:excludeFromRecents="true"/>
        <activity android:name="{JAVA}.BubbleActivity" android:exported="false" android:allowEmbedded="true"
            android:resizeableActivity="true" android:documentLaunchMode="always"/>
        <activity-alias android:name="{JAVA}.WebSessionStatusActivity" android:exported="false"
            android:targetActivity="{JAVA}.ChatFixtureActivity"/>"""
    permissions = "".join(f"""
    <uses-permission android:name="{name}"/>""" for name in CHAT_PERMISSIONS) if provider else ""
    return f"""<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{package}">
    <uses-sdk android:minSdkVersion="26" android:targetSdkVersion="34"/>{permissions}
    <application android:label="{label}" android:theme="@style/{theme}"
        android:allowBackup="false" android:debuggable="false" android:supportsRtl="true">
        <activity android:name="{JAVA}.MainActivity" android:exported="false"
            android:windowSoftInputMode="adjustResize|stateAlwaysHidden"/>
        <activity android:name="{JAVA}.{launcher}" android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN"/>
                <category android:name="android.intent.category.LAUNCHER"/>
            </intent-filter>
        </activity>{provider}
    </application>
</manifest>
"""


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE).stdout


def sha(data):
    return hashlib.sha256(data).hexdigest()


def check_offsets(apk, archive, abis=ABIS):
    # ZIP data starts after the *local* filename and extra fields. Signing can
    # change these offsets, so inspect the final file as well as using zipalign.
    with apk.open("rb") as stream:
        for abi in abis:
            entry = archive.getinfo(f"lib/{abi}/libmessenger_android.so")
            stream.seek(entry.header_offset)
            magic, name, extra = struct.unpack("<4s22xHH", stream.read(30))
            offset = stream.tell() + name + extra
            require(magic == b"PK\x03\x04" and entry.compress_type == zipfile.ZIP_STORED
                    and offset % 16384 == 0, f"Bad native alignment for {abi}")
            print(f"{abi} signed library offset {offset}")


def build(production, work, packets=False, updates=False, chat=False):
    if chat:
        package, label = "org.messengpui.chatfixture", "Offline chat test"
        launcher, fixture = "ChatFixtureActivity", "inbox_state_fixture"
    elif updates:
        package, label = "org.messengpui.updatedemo", "Update test"
        launcher, fixture = "UpdateDemoActivity", "inbox_packet_fixture"
    elif packets:
        package, label = "org.messengpui.packetdemo", "Packet test"
        launcher, fixture = "PacketDemoActivity", "inbox_packet_fixture"
    else:
        package, label = "org.messengpui.inboxdemo", "Inbox test"
        launcher, fixture = "InboxDemoActivity", "inbox_demo_fixture"

    sdk = Path(os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME")
               or Path.home() / "Android/Sdk").resolve()
    platform = sdk / "platforms/android-35/android.jar"
    tools = sdk / "build-tools/35.0.0"
    aapt, d8, align, signer = (tools / tool for tool in ("aapt2", "d8", "zipalign", "apksigner"))
    key = ROOT / ".cache/native-android/debug.keystore"
    require(key.is_file(), "Run the local production build first to create the debug key")

    def source(name):
        path = production / name
        require(path.resolve() == path and path.is_file(), f"Missing or linked input {path}")
        return path

    def inputs(directory, pattern):
        files = sorted(source(path) for path in (production / directory).rglob(pattern))
        require(files, f"Missing production inputs in {directory}")
        return files

    metadata = json.loads(source("manifest.json").read_text())
    abis = tuple(metadata["libraries"]) if chat else ABIS
    require(abis and set(abis).issubset({*ABIS, "armeabi-v7a"}), "Unknown production ABI")
    original = source("messenger-native.apk")
    require(metadata["package"] == PRODUCTION and sha(original.read_bytes()) == metadata["apk"]["sha256"],
            "Production APK does not match the build manifest")
    run(signer, "verify", original)
    classes = inputs("build/classes", "*.class")
    resources = inputs("build/resources", "*.flat")
    # Reproduce the inputs without the launcher first. This catches stale or
    # mixed intermediate files even if the supplied production APK is intact.
    dex_args = [d8, "--release", "--lib", platform, "--min-api", "26", "--output"]
    prod_dex = work / "production-dex"
    prod_dex.mkdir()
    run(*dex_args, prod_dex, *classes)
    prod_res = work / "production-resources.apk"
    # The build names the commit it was made from in the version.
    badging = subprocess.run([str(aapt), "dump", "badging", str(original)], check=True, capture_output=True, text=True)
    version = badging.stdout.split("versionName='", 1)[1].split("'", 1)[0]
    code = badging.stdout.split("versionCode='", 1)[1].split("'", 1)[0]
    run(aapt, "link", "-I", platform, "--manifest", TESTS.parent / "AndroidManifest.xml",
        "--min-sdk-version", "26", "--target-sdk-version", "35", "--version-code", code,
        "--version-name", version, "--replace-version", "--rename-manifest-package", PRODUCTION,
        "--rename-resources-package", PRODUCTION, "-o", prod_res, *resources)
    with zipfile.ZipFile(original) as apk, zipfile.ZipFile(prod_res) as linked:
        require(sorted(p.name for p in prod_dex.glob("*.dex")) == ["classes.dex"]
                and (prod_dex / "classes.dex").read_bytes() == apk.read("classes.dex"),
                "Production classes differ from the APK")
        require(all(linked.read(name) == apk.read(name) for name in linked.namelist()),
                "Production resources differ from the APK")
        payload = {}
        for abi in abis:
            name = f"lib/{abi}/libmessenger_android.so"
            data = source(name).read_bytes()
            require(sha(data) == metadata["libraries"][abi]["sha256"] and data == apk.read(name),
                    f"Production library mismatch for {abi}")
            payload[name] = data

    db = work / "inbox.sqlite"
    target = ROOT / "target" if chat else work / "cargo"
    print(run("cargo", "run", "--locked", "--offline", "-p", "messenger-android",
              "--example", fixture, "--target-dir", target, "--", db, *(["--stickers"] if chat else [])), end="")
    payload["assets/inbox.sqlite"] = db.read_bytes()
    if chat:
        from io import BytesIO
        from PIL import Image, ImageDraw
        # Wide and tall synthetic pictures expose stretching or an off-center crop.
        for version, size in ((15, (480, 320)), (16, (320, 480))):
            picture = Image.new("RGB", size, "#ff00ff")
            square = Image.new("RGB", (320, 320), "#5b56cd" if version == 15 else "#ffe2ad")
            draw = ImageDraw.Draw(square)
            if version == 15:
                draw.ellipse((161, 38, 270, 147), fill="#ffcb67")
                draw.polygon([(0, 220), (112, 65), (186, 170), (255, 111), (320, 194), (320, 320), (0, 320)], fill="#cec6ff")
                draw.polygon([(0, 245), (91, 161), (162, 218), (204, 183), (320, 251), (320, 320), (0, 320)], fill="#27346e")
                draw.rectangle((0, 246, 320, 320), fill="#77ddd0")
                draw.rounded_rectangle((76, 262, 200, 271), radius=4, fill="#e6fffb")
            else:
                draw.polygon([(49, 166), (57, 44), (124, 96), (196, 96), (263, 44), (271, 166)], fill="#e77346")
                draw.ellipse((46, 80, 274, 273), fill="#e77346")
                draw.ellipse((92, 150, 115, 179), fill="#342339")
                draw.ellipse((205, 150, 228, 179), fill="#342339")
                draw.ellipse((97, 186, 222, 260), fill="#fff6ea")
                draw.polygon([(139, 193), (181, 193), (160, 216)], fill="#342339")
                draw.arc((135, 205, 160, 230), 0, 180, fill="#342339", width=6)
                draw.arc((160, 205, 185, 230), 0, 180, fill="#342339", width=6)
            picture.paste(square, ((size[0]-320)//2, (size[1]-320)//2))
            data = BytesIO()
            picture.save(data, format="PNG")
            payload[f"assets/avatar-{version}.png"] = data.getvalue()
        # A small, original WebP set, with one two-frame animation. Never
        # put the synthetic sticker assets into the production package.
        import math
        for number, color in enumerate(("#fbac39", "#61d5a0", "#ff7699", "#a799fa", "#65beec")):
            frames = []
            for wink in range(2 if number == 4 else 1):
                sticker = Image.new("RGBA", (224, 224), (0, 0, 0, 0))
                draw = ImageDraw.Draw(sticker)
                outline = "#35284a"
                if number % 2 == 0:
                    for radius,fill in ((47,outline), (42,color)):
                        for n in range(6):
                            angle = math.pi * n / 3
                            x, y = 112 + 59*math.cos(angle), 112 + 59*math.sin(angle)
                            draw.ellipse((x-radius,y-radius,x+radius,y+radius),fill=fill)
                    draw.ellipse((58,58,166,166),fill="#fff1be",outline=outline,width=5)
                else:
                    draw.rounded_rectangle((18,30,206,194),radius=57,fill=color,outline=outline,width=7)
                    draw.arc((46,49,111,105),190,260,fill="white",width=7)
                draw.ellipse((81,99,94,116),fill=outline)
                if wink:
                    draw.line((131,109,144,109),fill=outline,width=5)
                else:
                    draw.ellipse((130,99,143,116),fill=outline)
                draw.arc((98,108,126,136),0,180,fill=outline,width=5)
                draw.ellipse((69,117,86,126),fill="#f69081")
                draw.ellipse((138,117,155,126),fill="#f69081")
                frames.append(sticker)
            data=BytesIO()
            frames[0].save(data,format="WEBP",lossless=True,save_all=True,append_images=frames[1:],duration=450,loop=0)
            payload[f"assets/sticker-{number}.webp"]=data.getvalue()
        # Equal-size conversion used to return a recycled last frame. Also
        # exercise the downscaled path. These files never go into production.
        for edge, delays in ((128, [500, 500]), (640, [500, 500]), (192, [240, 530])):
            data = BytesIO()
            frames = [Image.new("RGB", (edge, edge // 2), color) for color in ("red", "blue")]
            for frame in frames:
                # A persistent green strip checks the vertical orientation after GL upload.
                frame.paste("lime", (0, edge * 3 // 8, edge, edge // 2))
            frames[0].save(data, format="GIF", save_all=True, append_images=frames[1:], duration=delays, loop=0)
            payload[f"assets/test-{edge}.gif"] = data.getvalue()
        # One picture, stored in each EXIF orientation: upright, all eight look the same. The numbers
        # and one-pixel lines show whether a sharper part lines up with the picture under it.
        upright = Image.new("RGB", (3600, 2400), "#f4f1e8")
        draw = ImageDraw.Draw(upright)
        for x in range(0, 3600, 100):
            for y in range(0, 2400, 100):
                draw.rectangle((x, y, x + 99, y + 99), outline="#27346e")
                draw.text((x + 8, y + 8), f"{x // 100},{y // 100}", fill="#b3261e", font_size=26)
                for line in range(0, 40, 2):
                    draw.line((x + 50 + line, y + 50, x + 50 + line, y + 90), fill="black")
        undo = {2: Image.Transpose.FLIP_LEFT_RIGHT, 3: Image.Transpose.ROTATE_180, 4: Image.Transpose.FLIP_TOP_BOTTOM,
                5: Image.Transpose.TRANSPOSE, 6: Image.Transpose.ROTATE_90, 7: Image.Transpose.TRANSVERSE,
                8: Image.Transpose.ROTATE_270}
        clear = upright.convert("RGBA")
        clear.putalpha(Image.linear_gradient("L").resize(clear.size))
        for name, picture, form in [(str(n), upright.transpose(undo[n]) if n > 1 else upright, "JPEG") for n in range(1, 9)] + [
                ("png", upright, "PNG"), ("clear", clear, "PNG"), ("webp", upright, "WEBP")]:
            data = BytesIO()
            extra = {}
            if form == "JPEG":
                exif = Image.Exif()
                exif[274] = int(name)
                extra = {"exif": exif, "quality": 85}
            picture.save(data, format=form, **extra)
            payload[f"assets/sharp-{name}"] = data.getvalue()
        # Numbered pictures for the chat "Photo runs", so that each tile of a grid can be told apart.
        for number in range(1, 13):
            picture = Image.new("RGB", (960, 720), f"hsl({number * 30}, 55%, 45%)")
            draw = ImageDraw.Draw(picture)
            draw.text((480, 360), str(number), fill="white", font_size=300, anchor="mm")
            draw.rectangle((0, 0, 959, 719), outline="white", width=12)
            data = BytesIO()
            picture.save(data, format="JPEG", quality=85)
            payload[f"assets/run-{number}"] = data.getvalue()
        # Twelve seconds that show their own time, converted to a video on the device.
        frames = []
        for second in range(12):
            frame = Image.new("RGB", (480, 270), "#27346e")
            ImageDraw.Draw(frame).text((190, 80), str(second), fill="white", font_size=100)
            frames.append(frame)
        data = BytesIO()
        frames[0].save(data, format="GIF", save_all=True, append_images=frames[1:], duration=1000, loop=0)
        payload["assets/sharp-video"] = data.getvalue()
    manifest = work / "AndroidManifest.xml"
    manifest.write_text(demo_manifest(package, label, launcher), encoding="utf-8")
    unsigned = work / "unsigned.apk"
    run(aapt, "link", "-I", platform, "--manifest", manifest, "--version-code", "1",
        "--version-name", "0.1-inbox-demo", "-o", unsigned, *resources)
    launcher_classes = work / "classes"
    launcher_classes.mkdir()
    source_dir = TESTS / "inbox-device"
    sources = [source_dir / "InboxSeed.java", source_dir / f"{launcher}.java"]
    if packets or updates:
        sources.append(source_dir / "PacketDemo.java")
    run("javac", "-encoding", "UTF-8", "--release", "8", "-classpath",
        os.pathsep.join(map(str, [platform, production / "build/classes"])),
        "-d", launcher_classes, *sources)
    dex = work / "dex"
    dex.mkdir()
    run(*dex_args, dex, *classes, *sorted(launcher_classes.rglob("*.class")))
    payload.update({path.name: path.read_bytes() for path in sorted(dex.glob("*.dex"))})
    with zipfile.ZipFile(unsigned, "a") as archive:
        linked = {name: archive.read(name) for name in archive.namelist()}
        for name, data in payload.items():
            archive.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_STORED)
    aligned = work / "aligned.apk"
    signed = work / "inbox-demo.apk"
    run(align, "-P", "16", "4", unsigned, aligned)
    run(signer, "sign", "--ks", key, "--ks-key-alias", "androiddebugkey", "--ks-pass",
        "pass:android", "--key-pass", "pass:android", "--v1-signing-enabled", "false",
        "--v4-signing-enabled", "false", "--lib-page-alignment", "16384", "--out", signed, aligned)
    signatures = run(signer, "verify", "--verbose", signed)
    print(signatures, end="")
    for version in (2, 3):
        require(f"Verified using v{version} scheme (APK Signature Scheme v{version}): true" in signatures,
                f"Missing APK signature v{version}")
    run(align, "-c", "-P", "16", "4", signed)
    with zipfile.ZipFile(signed) as archive:
        expected = {**linked, **payload}
        require(sorted(archive.namelist()) == sorted(expected) and archive.testzip() is None
                and all(archive.read(k) == v for k, v in expected.items()), "Signed payload mismatch")
        check_offsets(signed, archive, abis)
    expected_permissions = [f"uses-permission: name='{name}'"
                            for name in (CHAT_PERMISSIONS if launcher == "ChatFixtureActivity" else ())]
    require(run(aapt, "dump", "permissions", signed).splitlines() == [f"package: {package}", *expected_permissions],
            "Unexpected package or permissions")
    badges = run(aapt, "dump", "badging", signed).splitlines()
    require(f"application-label:'{label}'" in badges and "application-debuggable" not in badges
            and any(line.startswith(f"launchable-activity: name='{JAVA}.{launcher}'")
                    for line in badges), "Unexpected app identity or launcher")
    return signed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--production", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--chat", action="store_true", help="Show the web inbox with an offline sender")
    mode.add_argument("--packets", action="store_true", help="Build the offline packet test launcher")
    mode.add_argument("--updates", action="store_true", help="Apply packets to an open inbox")
    args = parser.parse_args()
    production = args.production.resolve(strict=True)
    output = args.output.resolve()
    require(not output.is_relative_to(production) and not production.is_relative_to(output),
            "Output and production paths must be disjoint")
    require(not os.path.lexists(args.output), "Refusing to overwrite an existing output path")
    output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(dir=output) as temporary:
        os.environ.update(CARGO_NET_OFFLINE="true", RUSTUP_NO_UPDATE_CHECK="1", CARGO_BUILD_JOBS="2",
                          TMPDIR=temporary)
        signed = build(production, Path(temporary), args.packets, args.updates, args.chat)
        result = output / signed.name
        os.link(signed, result)
        print(f"{result}  SHA-256 {sha(result.read_bytes())}")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        raise SystemExit(f"{error.cmd[0]} exited with status {error.returncode}") from None
