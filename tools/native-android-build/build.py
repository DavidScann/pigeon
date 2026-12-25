#!/usr/bin/env python3
"""Offline Android native build: Rust JNI + Android Views, no Gradle or WebView."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import zipfile

# What a phone knows the app as. The Java package keeps its old name: Rust's JNI names are made from it.
PACKAGE = "moe.saltcute.messenger.rs"
ROOT = Path(__file__).resolve().parents[2]
ABIS = {
    "x86_64": ("x86_64-linux-android", "x86_64-linux-android"),
    "arm64-v8a": ("aarch64-linux-android", "aarch64-linux-android"),
    # Cheap and older phones, whose Android runs 32-bit apps only.
    "armeabi-v7a": ("armv7-linux-androideabi", "armv7a-linux-androideabi"),
}
# The Cargo profile of the shipped library, and the folder Cargo puts it in.
PROFILE = "android"


def run(*args, env=None):
    print("+", " ".join(str(arg) for arg in args), flush=True)
    subprocess.run([str(arg) for arg in args], cwd=ROOT, env=env, check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def tool(path):
    if not path.is_file():
        raise SystemExit(f"Required installed tool missing: {path}")
    return path


def source_identity():
    paths = [ROOT / "Cargo.toml", ROOT / "Cargo.lock"]
    # Hash every first-party crate that can affect the JNI artifact, including
    # protocol decoding pulled transitively through messenger-core.
    for relative in ["crates/messenger-core", "crates/messenger-protocol", "crates/messenger-android", "crates/messenger-e2ee", "crates/messenger-signal", "apps/android-native", "tools/native-android-build"]:
        paths.extend(path for path in (ROOT / relative).rglob("*") if path.is_file() and "__pycache__" not in path.parts)
    records = {str(path.relative_to(ROOT)): digest(path) for path in sorted(set(paths))}
    joined = "".join(f"{name}\0{sha}\n" for name, sha in records.items())
    return records, hashlib.sha256(joined.encode()).hexdigest()


def zip_add(archive, source, name):
    info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
    info.external_attr = 0o100644 << 16
    info.compress_type = zipfile.ZIP_STORED
    archive.writestr(info, source.read_bytes())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, default=Path(os.environ.get("ANDROID_SDK_ROOT", os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))))
    parser.add_argument("--ndk", type=Path, help="Installed NDK directory; defaults to SDK/ndk/27.1.12297006")
    parser.add_argument("--build-tools", default="35.0.0")
    parser.add_argument("--platform", default="android-35")
    parser.add_argument("--abi", choices=["all", *ABIS], default="all")
    parser.add_argument("--native-only", action="store_true")
    parser.add_argument("--shape-recorder", action="store_true",
                        help="Count the shape of server answers, for one approved read-only check; verify.py refuses the build")
    parser.add_argument("--skip-native", action="store_true", help="Reuse already built .so files for UI iteration")
    parser.add_argument("--output", type=Path, default=ROOT / "artifacts/native-android")
    args = parser.parse_args()
    sdk = args.sdk.resolve()
    ndk = (args.ndk or sdk / "ndk/27.1.12297006").resolve()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    build = output / "build"
    build.mkdir(exist_ok=True)
    selected = ABIS if args.abi == "all" else {args.abi: ABIS[args.abi]}
    native = {}
    for abi, (target, clang_target) in selected.items():
        library = output / "lib" / abi / "libmessenger_android.so"
        if not args.skip_native:
            compiler_dir = ndk / "toolchains/llvm/prebuilt/linux-x86_64/bin"
            compiler = tool(compiler_dir / f"{clang_target}26-clang")
            env = os.environ.copy()
            env[f"CARGO_TARGET_{target.upper().replace('-', '_')}_LINKER"] = str(compiler)
            env[f"CC_{target.replace('-', '_')}"] = str(compiler)
            env[f"AR_{target.replace('-', '_')}"] = str(tool(compiler_dir / "llvm-ar"))
            # Panic messages carry source paths. The build machine's own folders stay out of the APK.
            flags = ["-C", "link-arg=-Wl,-z,max-page-size=16384"]
            for place, name in ((Path.home(), "/home"), (Path(env.get("CARGO_HOME", Path.home() / ".cargo")), "/cargo"), (ROOT, "/messenger-rs")):
                flags.append(f"--remap-path-prefix={place}={name}")
            env.pop("RUSTFLAGS", None)
            env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
            features = ["--features", "shape-recorder"] if args.shape_recorder else []
            run("cargo", "build", "--profile", PROFILE, "--locked", "--offline", "-p", "messenger-android", *features, "--target", target, "--target-dir", output / "cargo", env=env)
            library.parent.mkdir(parents=True, exist_ok=True)
            # The unstripped library stays in the cargo folder, to read a crash trace with.
            built = output / "cargo" / target / PROFILE / "libmessenger_android.so"
            run(tool(compiler_dir / "llvm-strip"), "--strip-unneeded", "-o", library, built)
        tool(library)
        native[abi] = {"path": str(library.relative_to(ROOT)), "sha256": digest(library), "bytes": library.stat().st_size}
    apk = None
    derived_assets = {}
    if not args.native_only:
        from registration_art import ASSET_NAME, SOURCE_PNG, derive_registration_art
        art_asset = build / "assets" / ASSET_NAME
        try:
            derived_assets[f"assets/{ASSET_NAME}"] = derive_registration_art(ROOT / SOURCE_PNG, art_asset)
        except ValueError as error:
            raise SystemExit(str(error)) from error
        app = ROOT / "apps/android-native"
        android_jar = tool(sdk / "platforms" / args.platform / "android.jar")
        tools = sdk / "build-tools" / args.build_tools
        aapt2, d8, zipalign, apksigner = [tool(tools / name) for name in ["aapt2", "d8", "zipalign", "apksigner"]]
        for name in ["resources", "generated", "classes", "dex"]:
            path = build / name
            if path.exists():
                shutil.rmtree(path)
            path.mkdir()
        resource_dir = app / "res"
        resource_args = []
        if resource_dir.is_dir():
            run(aapt2, "compile", "--dir", resource_dir, "-o", build / "resources")
            resource_args = [str(path) for path in sorted((build / "resources").rglob("*.flat"))]
        base = build / "resources.apk"
        # Settings shows this, so that a phone can say which build it has.
        head = subprocess.check_output(["git", "rev-parse", "--short=8", "HEAD"], cwd=ROOT, text=True).strip()
        edited = subprocess.check_output(["git", "status", "--porcelain", "-uno"], cwd=ROOT, text=True).strip()
        version = "0.1-" + head + ("-edited" if edited else "")
        run(aapt2, "link", "-I", android_jar, "--manifest", tool(app / "AndroidManifest.xml"), "--min-sdk-version", "26", "--target-sdk-version", "35", "--version-code", "1", "--version-name", version, "--replace-version", "--rename-manifest-package", PACKAGE, "--rename-resources-package", PACKAGE, "--java", build / "generated", "-o", base, *resource_args)
        sources = sorted((app / "src").rglob("*.java")) + sorted((build / "generated").rglob("*.java"))
        if not sources:
            raise SystemExit("No Android Java sources found")
        run("javac", "-encoding", "UTF-8", "--release", "8", "-classpath", android_jar, "-d", build / "classes", *sources)
        classes = sorted((build / "classes").rglob("*.class"))
        run(d8, "--release", "--lib", android_jar, "--min-api", "26", "--output", build / "dex", *classes)
        unsigned = build / "unsigned.apk"
        shutil.copy2(base, unsigned)
        with zipfile.ZipFile(unsigned, "a") as archive:
            zip_add(archive, art_asset, f"assets/{ASSET_NAME}")
            for path in sorted((build / "dex").glob("*.dex")):
                zip_add(archive, path, path.name)
            for abi in selected:
                zip_add(archive, output / "lib" / abi / "libmessenger_android.so", f"lib/{abi}/libmessenger_android.so")
        aligned = build / "aligned.apk"
        run(zipalign, "-P", "16", "-f", "4", unsigned, aligned)
        run(zipalign, "-c", "-P", "16", "4", aligned)
        # Local development signing identity; never a production signing key.
        key = ROOT / ".cache/native-android/debug.keystore"
        key.parent.mkdir(parents=True, exist_ok=True)
        if not key.exists():
            run("keytool", "-genkeypair", "-keystore", key, "-storepass", "android", "-keypass", "android", "-alias", "androiddebugkey", "-dname", "CN=Native Android Local Demo,O=messengpui,C=US", "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000")
        apk = output / "messenger-native.apk"
        run(apksigner, "sign", "--ks", key, "--ks-key-alias", "androiddebugkey", "--ks-pass", "pass:android", "--key-pass", "pass:android", "--lib-page-alignment", "16384", "--out", apk, aligned)
        run(apksigner, "verify", "--verbose", apk)
        # Signing can change offsets. Check the file a device actually installs.
        run(zipalign, "-c", "-P", "16", "4", apk)
    records, source_sha = source_identity()
    metadata = {
        "schema_version": 1, "package": PACKAGE, "contract_version": 1,
        "source_sha256": source_sha, "source_files": records,
        "git_head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "sdk": str(sdk), "ndk": str(ndk), "build_tools": args.build_tools, "platform": args.platform,
        "libraries": native, "apk": None if apk is None else {"path": str(apk.relative_to(ROOT)), "sha256": digest(apk), "bytes": apk.stat().st_size},
        "derived_assets": derived_assets,
        "architecture": "Android Views and Rust through JNI, with account-scoped inbox sync and opt-in sending",
    }
    if args.shape_recorder:
        metadata["shape_recorder"] = True
    (output / "manifest.json").write_text(json.dumps(metadata, indent=2) + "\n")
    print(json.dumps({"manifest": str(output / "manifest.json"), "source_sha256": source_sha, "libraries": native, "apk": metadata["apk"]}, indent=2))


if __name__ == "__main__":
    main()
