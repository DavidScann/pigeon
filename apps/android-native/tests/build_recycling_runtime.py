#!/usr/bin/env python3
"""Build an isolated Android ListView regression APK from a pinned production build."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import zipfile

ROOT=Path(__file__).resolve().parents[3]
SDK=Path(__import__('os').environ.get('ANDROID_HOME', Path.home()/'Android/Sdk'))
TOOLS=SDK/'build-tools/35.0.0'
JAR=SDK/'platforms/android-35/android.jar'

def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def run(*command):subprocess.run([str(value) for value in command],check=True)
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--production',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    args=parser.parse_args();production=args.production.resolve();out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
    manifest=production/'manifest.json';receipt=json.loads(manifest.read_text())
    # Helper source may evolve after a failed assertion. Product Java must still
    # match the exact classes this helper exercises; Cargo/native code is unused.
    for name,expected in receipt['source_files'].items():
        if name.startswith('apps/android-native/src/') and sha(ROOT/name)!=expected:raise SystemExit('Product Java drift after production build: '+name)
    classes=out/'classes';dex=out/'dex'
    for directory in (classes,dex):
        if directory.exists():shutil.rmtree(directory)
        directory.mkdir()
    source=ROOT/'apps/android-native/tests/RecycledListRegressionActivity.java'
    run('javac','--release','8','-encoding','UTF-8','-classpath',str(JAR)+':'+str(production/'build/classes'),'-d',classes,source)
    app_manifest=out/'AndroidManifest.xml'
    app_manifest.write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="org.messengpui.recyclingtest"><application android:debuggable="true" android:label="Native recycling regression" android:theme="@android:style/Theme.Material.Light.NoActionBar"><activity android:name="org.messengpui.nativeapp.RecycledListRegressionActivity" android:exported="true"/></application></manifest>')
    run(TOOLS/'aapt2','link','-I',JAR,'--manifest',app_manifest,'--min-sdk-version','26','--target-sdk-version','35','-o',out/'resources.apk')
    all_classes=sorted((production/'build/classes').rglob('*.class'))+sorted(classes.rglob('*.class'))
    run(TOOLS/'d8','--lib',JAR,'--min-api','26','--output',dex,*all_classes)
    unsigned=out/'unsigned.apk'
    with zipfile.ZipFile(unsigned,'w',compression=zipfile.ZIP_DEFLATED) as archive:
        with zipfile.ZipFile(out/'resources.apk') as resources:
            for item in resources.infolist():archive.writestr(item,resources.read(item))
        archive.write(dex/'classes.dex','classes.dex')
    run(TOOLS/'zipalign','-p','-f','16',unsigned,out/'aligned.apk')
    apk=out/'native-recycling-regression.apk'
    run(TOOLS/'apksigner','sign','--ks',ROOT/'.cache/native-android/debug.keystore','--ks-key-alias','androiddebugkey','--ks-pass','pass:android','--key-pass','pass:android','--out',apk,out/'aligned.apk')
    run(TOOLS/'apksigner','verify',apk)
    result={'apk':str(apk),'apk_sha256':sha(apk),'production_manifest_sha256':sha(manifest),'test_source_sha256':sha(source),'production_classes':{str(p.relative_to(production)):sha(p) for p in sorted((production/'build/classes').rglob('*.class'))}}
    (out/'receipt.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))
if __name__=='__main__':main()
