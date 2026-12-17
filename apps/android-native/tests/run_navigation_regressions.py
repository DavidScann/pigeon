#!/usr/bin/env python3
"""Offline navigation policy tests and full native Android source API compilation."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]


def run(*args):
    subprocess.run([str(arg) for arg in args], cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, default=Path(os.environ.get("ANDROID_SDK_ROOT", os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))))
    args = parser.parse_args()
    android_jar = args.sdk.resolve() / "platforms/android-35/android.jar"
    if not android_jar.is_file():
        raise SystemExit("Installed Android 35 jar is required; no downloads are performed.")
    source = ROOT / "apps/android-native/src"
    policy = source / "org/messengpui/nativeapp/NativeNavigationState.java"
    test = ROOT / "apps/android-native/tests/navigation-host/NativeNavigationStateTest.java"
    with tempfile.TemporaryDirectory(prefix="messengpui-navigation-") as temporary:
        output = Path(temporary)
        host = output / "host"
        sdk = output / "sdk"
        host.mkdir()
        sdk.mkdir()
        run("javac", "--release", "8", "-d", host, policy, test)
        run("java", "-cp", host, "org.messengpui.nativeapp.NativeNavigationStateTest")
        run("javac", "--release", "8", "-d", host,
            source / "org/messengpui/nativeapp/NativeAuthLayoutPolicy.java",
            ROOT / "apps/android-native/tests/navigation-host/NativeAuthLayoutPolicyTest.java")
        run("java", "-cp", host, "org.messengpui.nativeapp.NativeAuthLayoutPolicyTest")
        run("javac", "-encoding", "UTF-8", "--release", "8", "-classpath", android_jar,
            "-d", sdk, *sorted(source.rglob("*.java")))
    print("PASS complete native Android source API compilation; Activity recreation runtime untested")


if __name__ == "__main__":
    main()
