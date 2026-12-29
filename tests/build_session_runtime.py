#!/usr/bin/env python3
"""Build a permission-free synthetic Android Keystore test as session-runtime.apk.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "org.messengpui.sessionregression"
JAVA = "org.messengpui.nativeapp"
SRC = ROOT / "apps/android-native/src/org/messengpui/nativeapp"


def run(*arguments):
    subprocess.run([str(argument) for argument in arguments], check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "artifacts/native-android-session-runtime")
    parser.add_argument("--sdk", type=Path, default=Path(os.environ.get("ANDROID_HOME")
                        or os.environ.get("ANDROID_SDK_ROOT") or Path.home() / "Android/Sdk"))
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    build_tools = args.sdk / "build-tools/35.0.0"
    jar = args.sdk / "platforms/android-35/android.jar"
    activity = f"{JAVA}.SessionStoreRegressionActivity"
    sources = [SRC / "NativeSessionStore.java", SRC / "Accounts.java", ROOT / "tests/SessionStoreRegressionActivity.java"]
    with tempfile.TemporaryDirectory(prefix="session-runtime-build-") as temporary:
        build = Path(temporary)
        classes, dex = build / "classes", build / "dex"
        classes.mkdir()
        dex.mkdir()
        manifest = build / "AndroidManifest.xml"
        manifest.write_text(f'''<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{PACKAGE}">
<uses-sdk android:minSdkVersion="26" android:targetSdkVersion="35"/>
<application android:label="Synthetic Session Regression" android:allowBackup="false" android:debuggable="true" android:theme="@android:style/Theme.Material.Light.NoActionBar">
<activity android:name="{activity}" android:exported="true"><intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity>
</application></manifest>\n''', encoding="utf-8")
        run("javac", "--release", "8", "-encoding", "UTF-8", "-classpath", jar, "-d", classes, *sources)
        run(build_tools / "aapt2", "link", "-I", jar, "--manifest", manifest,
            "--min-sdk-version", "26", "--target-sdk-version", "35", "-o", build / "resources.apk")
        run(build_tools / "d8", "--lib", jar, "--min-api", "26", "--output", dex, *sorted(classes.rglob("*.class")))
        unsigned, aligned = build / "resources.apk", build / "aligned.apk"
        with zipfile.ZipFile(unsigned, "a") as archive:
            archive.write(dex / "classes.dex", "classes.dex")
        run(build_tools / "zipalign", "-p", "-f", "16", unsigned, aligned)
        keystore = build / "synthetic-debug.keystore"
        run("keytool", "-genkeypair", "-keystore", keystore, "-storepass", "android", "-keypass", "android",
            "-alias", "androiddebugkey", "-dname", "CN=Synthetic Session Regression", "-keyalg", "RSA", "-keysize", "2048", "-validity", "3650")
        apk = output / "session-runtime.apk"
        run(build_tools / "apksigner", "sign", "--ks", keystore, "--ks-key-alias", "androiddebugkey",
            "--ks-pass", "pass:android", "--key-pass", "pass:android", "--out", apk, aligned)
        run(build_tools / "apksigner", "verify", apk)
        print(json.dumps({"apk": str(apk), "apk_sha256": digest(apk), "package": PACKAGE}))


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        raise SystemExit(f"{error.cmd[0]} exited with status {error.returncode}") from None
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as error:
        raise SystemExit(f"Invalid build input or output — {error}") from None
