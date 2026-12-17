#!/usr/bin/env python3
"""Build a permission-free synthetic Android Keystore test as session-runtime.apk.

By default run the store regression build. Use --production DIR with a signed
local native build and a fresh output directory for the three-launch recovery test.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "org.messengpui.sessionregression"
RECOVERY_PACKAGE = "org.messengpui.sessionrecovery"
JAVA = "org.messengpui.nativeapp"
SRC = ROOT / "apps/android-native/src/org/messengpui/nativeapp"
PRODUCTION_MANIFEST = "apps/android-native/AndroidManifest.xml"
RECOVERY_SOURCES = ("NativeCore", "NativeLoginSession", "NativeLoginBackend",
                    "NativeLoginCoordinator", "NativeLoginResult", "NativeRuntimeIdentity",
                    "NativeSessionStore")
LIBRARIES = {abi: f"lib/{abi}/libmessenger_android.so" for abi in ("arm64-v8a", "x86_64")}


def run(*arguments):
    subprocess.run([str(argument) for argument in arguments], check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def inspect(*arguments):
    return subprocess.check_output(arguments, text=True)


def verify_signature(tools, apk):
    report = inspect(tools / "apksigner", "verify", "--verbose", "--print-certs", apk)
    for version in (2, 3):
        require(f"Verified using v{version} scheme (APK Signature Scheme v{version}): true" in report,
                f"Missing v{version} signature on {apk.name}")
    certs = re.findall(r"^Signer #\d+ certificate SHA-256 digest: ([0-9a-f]{64})$", report, re.M)
    require(len(certs) == 1, f"Expected one signing certificate on {apk.name}")
    return certs[0]


def check_identity(tools, apk, package):
    badges = inspect(tools / "aapt2", "dump", "badging", apk).splitlines()
    # The native manifest targets Android 14, even though it compiles with API 35.
    require(badges[0].startswith(f"package: name='{package}' ")
            and "minSdkVersion:'26'" in badges and "targetSdkVersion:'34'" in badges,
            f"Unexpected package or SDK levels in {apk.name}")
    return badges


def production_inputs(directory, tools, sources, build):
    metadata = directory / "manifest.json"
    original = directory / "messenger-native.apk"
    for path in (metadata, original):
        require(path.is_file() and not path.is_symlink(), f"Missing or linked input {path}")
    raw = metadata.read_bytes()
    data = json.loads(raw)
    require(data["schema_version"] == data["contract_version"] == 1 and data["package"] == JAVA
            and data["platform"] == "android-35" and data["build_tools"] == tools.name,
            "Unexpected production manifest, contract or build tools")
    pins = data["source_files"]
    for name, actual in sources.items():
        require(pins.get(name) == actual, f"Production source mismatch for {name}")
    joined = "".join(f"{name}\0{pins[name]}\n" for name in sorted(pins, key=Path))
    require(hashlib.sha256(joined.encode()).hexdigest() == data["source_sha256"],
            "Production source manifest hash mismatch")

    # Verify and extract from the same snapshot, ignoring loose build outputs.
    apk = build / original.name
    apk.write_bytes(original.read_bytes())
    require(data["apk"] and digest(apk) == data["apk"]["sha256"]
            and apk.stat().st_size == data["apk"]["bytes"],
            "Production APK does not match manifest.json")
    cert = verify_signature(tools, apk)
    check_identity(tools, apk, JAVA)
    with zipfile.ZipFile(apk) as archive:
        names = [name for name in archive.namelist() if name.startswith("lib/") and name.endswith(".so")]
        require(sorted(names) == sorted(LIBRARIES.values()) and set(data["libraries"]) == set(LIBRARIES),
                "Unexpected production native libraries")
        libs = {name: archive.read(name) for name in names}
        for abi, name in LIBRARIES.items():
            pin = data["libraries"][abi]
            require(hashlib.sha256(libs[name]).hexdigest() == pin["sha256"] and len(libs[name]) == pin["bytes"],
                    f"Production library mismatch for {abi}")
        manifest_hash = hashlib.sha256(archive.read("AndroidManifest.xml")).hexdigest()
    return libs, {
        "package": JAVA, "contract_version": data["contract_version"], "git_head": data["git_head"],
        "manifest_sha256": hashlib.sha256(raw).hexdigest(), "source_sha256": data["source_sha256"],
        "manifest_source_sha256": sources[PRODUCTION_MANIFEST],
        "apk_sha256": data["apk"]["sha256"], "android_manifest_sha256": manifest_hash,
        "signer_sha256": cert,
    }


def verify_recovery(tools, apk, activity, production, payload):
    require(verify_signature(tools, apk) == production["signer_sha256"],
            "Recovery APK and production APK have different development signers")
    run(tools / "zipalign", "-c", "-P", "16", "4", apk)
    badges = check_identity(tools, apk, RECOVERY_PACKAGE)
    require(inspect(tools / "aapt2", "dump", "permissions", apk).strip() == f"package: {RECOVERY_PACKAGE}",
            "Recovery APK requests permissions")
    require("application-debuggable" not in badges
            and any(line.startswith(f"launchable-activity: name='{activity}'") for line in badges),
            "Unexpected recovery app flags or launcher")
    tree = inspect(tools / "aapt2", "dump", "xmltree", "--file", "AndroidManifest.xml", apk)
    for flag in ("allowBackup", "debuggable"):
        require(re.search(rf":{flag}\(0x[0-9a-f]+\)=false$", tree, re.M), f"Expected {flag}=false")
    with zipfile.ZipFile(apk) as archive:
        require(sorted(archive.namelist()) == sorted(payload)
                and all(archive.read(name) == content for name, content in payload.items()),
                "Recovery APK payload differs from the verified inputs")
        require(all(archive.getinfo(name).compress_type == zipfile.ZIP_STORED for name in LIBRARIES.values()),
                "Expected uncompressed native libraries")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--production", type=Path, metavar="DIR", help="Use this local native build for recovery")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--sdk", type=Path, default=Path(os.environ.get("ANDROID_HOME")
                        or os.environ.get("ANDROID_SDK_ROOT") or Path.home() / "Android/Sdk"))
    args = parser.parse_args()
    recovery = args.production is not None
    default = "native-android-session-recovery" if recovery else "native-android-session-runtime"
    output = (args.output or ROOT / "artifacts" / default).resolve()
    if recovery:
        directory = args.production.resolve(strict=True)
        require(not output.is_relative_to(directory) and not directory.is_relative_to(output),
                "Output and production paths must be disjoint")
        require(not os.path.lexists(args.output or output), "Use a fresh recovery output directory")
        output.parent.mkdir(parents=True, exist_ok=True)
    else:
        output.mkdir(parents=True, exist_ok=True)
    build_tools = args.sdk / "build-tools/35.0.0"
    jar = args.sdk / "platforms/android-35/android.jar"
    package = RECOVERY_PACKAGE if recovery else PACKAGE
    launcher = "SessionRecoveryActivity" if recovery else "SessionStoreRegressionActivity"
    activity = f"{JAVA}.{launcher}"
    label = "Synthetic Session Recovery" if recovery else "Synthetic Session Regression"
    target = 34 if recovery else 35
    sources = [SRC / f"{name}.java" for name in (RECOVERY_SOURCES if recovery else ("NativeSessionStore",))]
    sources.append(ROOT / "tests" / f"{launcher}.java")
    with tempfile.TemporaryDirectory(prefix="session-runtime-build-", dir=output.parent if recovery else None) as temporary:
        build = Path(temporary)
        # Compile the exact bytes we hash, even when the checkout is being edited.
        before = {}
        staged = []
        for source in sources:
            snapshot = build / source.name
            snapshot.write_bytes(source.read_bytes())
            before[str(source.relative_to(ROOT))] = digest(snapshot)
            staged.append(snapshot)
        payload = {}
        if recovery:
            inputs = {name: sha for name, sha in before.items() if name.startswith("apps/")}
            inputs[PRODUCTION_MANIFEST] = digest(ROOT / PRODUCTION_MANIFEST)
            payload, production = production_inputs(directory, build_tools, inputs, build)
        classes, dex = build / "classes", build / "dex"
        classes.mkdir()
        dex.mkdir()
        manifest = build / "AndroidManifest.xml"
        manifest.write_text(f'''<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{package}">
<uses-sdk android:minSdkVersion="26" android:targetSdkVersion="{target}"/>
<application android:label="{label}" android:allowBackup="false" android:debuggable="{'false' if recovery else 'true'}" android:theme="@android:style/Theme.Material.Light.NoActionBar">
<activity android:name="{activity}" android:exported="true"><intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity>
</application></manifest>\n''', encoding="utf-8")
        run("javac", "--release", "8", "-encoding", "UTF-8", "-classpath", jar, "-d", classes, *staged)
        run(build_tools / "aapt2", "link", "-I", jar, "--manifest", manifest,
            "--min-sdk-version", "26", "--target-sdk-version", str(target), "-o", build / "resources.apk")
        run(build_tools / "d8", "--lib", jar, "--min-api", "26", "--output", dex, *sorted(classes.rglob("*.class")))
        require(list(dex.glob("*.dex")) == [dex / "classes.dex"], "Expected exactly one DEX file")
        payload["classes.dex"] = (dex / "classes.dex").read_bytes()
        unsigned, aligned = build / "resources.apk", build / "aligned.apk"
        with zipfile.ZipFile(unsigned, "a") as archive:
            linked = {name: archive.read(name) for name in archive.namelist()}
            for name, content in payload.items():
                archive.writestr(zipfile.ZipInfo(name), content,
                                 compress_type=zipfile.ZIP_STORED if recovery else zipfile.ZIP_DEFLATED)
        options = []
        if recovery:
            run(build_tools / "zipalign", "-P", "16", "4", unsigned, aligned)
            keystore = ROOT / ".cache/native-android/debug.keystore"
            require(keystore.is_file(), "Missing local development signing key")
            options = ["--v1-signing-enabled", "false", "--v4-signing-enabled", "false",
                       "--lib-page-alignment", "16384"]
        else:
            run(build_tools / "zipalign", "-p", "-f", "16", unsigned, aligned)
            keystore = build / "synthetic-debug.keystore"
            run("keytool", "-genkeypair", "-keystore", keystore, "-storepass", "android", "-keypass", "android",
                "-alias", "androiddebugkey", "-dname", "CN=Synthetic Session Regression", "-keyalg", "RSA", "-keysize", "2048", "-validity", "3650")
        apk = (build if recovery else output) / "session-runtime.apk"
        run(build_tools / "apksigner", "sign", "--ks", keystore, "--ks-key-alias", "androiddebugkey",
            "--ks-pass", "pass:android", "--key-pass", "pass:android", *options, "--out", apk, aligned)
        if recovery:
            verify_recovery(build_tools, apk, activity, production, {**linked, **payload})
            require(digest(directory / "manifest.json") == production["manifest_sha256"]
                    and digest(directory / "messenger-native.apk") == production["apk_sha256"]
                    and digest(ROOT / PRODUCTION_MANIFEST) == production["manifest_source_sha256"],
                    "Production inputs changed during build")
        else:
            run(build_tools / "apksigner", "verify", apk)
        if before != {str(source.relative_to(ROOT)): digest(source) for source in sources}:
            raise SystemExit("Source changed during helper build; do not run this APK")
        receipt = {"schema_version": 1, "package": package, "synthetic_only": True,
                   "network_permission": False, "minimum_api": 26, "target_api": target,
                   "apk_sha256": digest(apk), "sources": before}
        if recovery:
            receipt.update(activity=activity, production=production, permissions=[], debuggable=False,
                           allow_backup=False, signer_sha256=production["signer_sha256"],
                           android_manifest_sha256=hashlib.sha256(linked["AndroidManifest.xml"]).hexdigest(),
                           builder_sha256=digest(Path(__file__)), android_jar_sha256=digest(jar),
                           platform="android-35", build_tools=build_tools.name,
                           libraries={abi: {"path": name, "sha256": hashlib.sha256(payload[name]).hexdigest(),
                                            "bytes": len(payload[name])} for abi, name in LIBRARIES.items()})
            output.mkdir()
            apk = apk.rename(output / apk.name)
        (output / "build-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({"apk": str(apk), "apk_sha256": receipt["apk_sha256"], "package": package}))


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        raise SystemExit(f"{error.cmd[0]} exited with status {error.returncode}") from None
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as error:
        raise SystemExit(f"Invalid build input or output — {error}") from None
