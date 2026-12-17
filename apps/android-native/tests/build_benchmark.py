#!/usr/bin/env python3
"""Build an isolated test APK using the already-built production classes and frozen JNI libraries."""
import argparse
import hashlib
import shutil
import json
from pathlib import Path
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[3]
OUT = ROOT / 'artifacts/native-android-t13'
BENCH = OUT / 'benchmark'
SDK = Path('/home/user/Android/Sdk')
BUILD = SDK / 'build-tools/35.0.0'
JAR = SDK / 'platforms/android-35/android.jar'


def run(*args):
    subprocess.run([str(x) for x in args], check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--fixture', type=Path, help='Exact frozen T12 fixture JSON; copied into ignored benchmark assets')
    args = parser.parse_args()
    BENCH.mkdir(parents=True, exist_ok=True)
    fixture = BENCH / 'fixture-10000.json'
    if args.fixture and args.fixture.resolve() != fixture.resolve():
        shutil.copyfile(args.fixture, fixture)
    expected = '93c77f6dac5356b5b2dda4504be529e5411bbf9671bc9292a37fec0dc3f339a2'
    if not fixture.is_file() or digest(fixture) != expected:
        raise SystemExit('Place the frozen T12 fixture at ' + str(fixture) + ' (SHA256 ' + expected + ')')
    classes = BENCH / 'classes'
    classes.mkdir(exist_ok=True)
    dex = BENCH / 'dex'
    dex.mkdir(exist_ok=True)
    run('javac', '--release', '8', '-encoding', 'UTF-8', '-classpath',
        str(JAR) + ':' + str(OUT / 'build/classes'), '-d', classes,
        ROOT / 'apps/android-native/tests/InputBenchmarkActivity.java',
        ROOT / 'apps/android-native/tests/NativeViewRegressionActivity.java')
    run(BUILD / 'aapt2', 'link', '-I', JAR, '--manifest',
        ROOT / 'apps/android-native/tests/AndroidManifest.xml', '--min-sdk-version', '26',
        '--target-sdk-version', '35', '-o', BENCH / 'resources.apk')
    all_classes = sorted((OUT / 'build/classes').rglob('*.class')) + sorted(classes.rglob('*.class'))
    run(BUILD / 'd8', '--lib', JAR, '--min-api', '26', '--output', dex, *all_classes)
    unsigned = BENCH / 'unsigned.apk'
    with zipfile.ZipFile(unsigned, 'w', compression=zipfile.ZIP_DEFLATED) as archive:
        with zipfile.ZipFile(BENCH / 'resources.apk') as resources:
            for item in resources.infolist():
                archive.writestr(item, resources.read(item))
        archive.write(dex / 'classes.dex', 'classes.dex')
        archive.write(fixture, 'assets/fixture-10000.json')
        for abi in ['x86_64', 'arm64-v8a']:
            archive.write(OUT / 'lib' / abi / 'libmessenger_android.so',
                          'lib/' + abi + '/libmessenger_android.so')
    run(BUILD / 'zipalign', '-p', '-f', '16', unsigned, BENCH / 'aligned.apk')
    apk = BENCH / 'native-input-benchmark.apk'
    run(BUILD / 'apksigner', 'sign', '--ks', ROOT / '.cache/native-android/debug.keystore',
        '--ks-key-alias', 'androiddebugkey', '--ks-pass', 'pass:android', '--key-pass',
        'pass:android', '--out', apk, BENCH / 'aligned.apk')
    run(BUILD / 'apksigner', 'verify', apk)
    files = sorted((ROOT / 'apps/android-native/tests').glob('*'))
    receipt = {'apk': str(apk.relative_to(ROOT)), 'apk_sha256': digest(apk),
               'fixture_sha256': digest(fixture),
               'production_receipt_sha256': digest(OUT / 'manifest.json'),
               'production_classes': {str(p.relative_to(ROOT)): digest(p)
                                      for p in sorted((OUT / 'build/classes').rglob('*.class'))},
               'test_sources': {str(p.relative_to(ROOT)): digest(p) for p in files if p.is_file()}}
    (BENCH / 'receipt.json').write_text(json.dumps(receipt, indent=2) + '\n')
    print(json.dumps({'apk': str(apk), 'sha256': digest(apk)}))


if __name__ == '__main__':
    main()
