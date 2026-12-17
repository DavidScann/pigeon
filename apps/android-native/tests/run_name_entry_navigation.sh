#!/usr/bin/env bash
set -euo pipefail

# Assemble an isolated test APK from an already-built production candidate.
# Optional third argument --run-pixel preserves the two-Back route on emulator-5554.
# --run-empty-next additionally taps Next once with both names empty before Back.
# Neither route chooses a contacts-permission action or enters account data.
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
production=${1:-"$root/artifacts/native-android-t25"}
test_root=${2:-"$production/name-entry-test"}
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-"$HOME/Android/Sdk"}}
android_jar="$sdk/platforms/android-35/android.jar"
build_tools="$sdk/build-tools/35.0.0"
for required in "$android_jar" "$build_tools/aapt2" "$build_tools/d8" "$build_tools/zipalign" "$build_tools/apksigner" "$production/build/resources.apk" "$production/build/classes"; do
    test -e "$required" || { echo "required production/build input missing: $required" >&2; exit 1; }
done
rm -rf -- "$test_root"
mkdir -p -- "$test_root"/generated "$test_root"/classes "$test_root"/dex
manifest="$test_root/AndroidManifest.xml"
cat > "$manifest" <<'MANIFEST'
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="org.messengpui.nativeapp" android:versionCode="1" android:versionName="0.1.0-name-entry-test">
    <uses-sdk android:minSdkVersion="26" android:targetSdkVersion="34" />
    <uses-permission android:name="android.permission.READ_CONTACTS" />
    <application android:label="Messenger" android:theme="@style/AppTheme" android:debuggable="true" android:allowBackup="false">
        <activity android:name=".MainActivity" android:exported="false" />
        <activity android:name=".NativeViewRegressionActivity" android:exported="true">
            <intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter>
        </activity>
    </application>
</manifest>
MANIFEST

mapfile -t resource_args < <(find "$production/build/resources" -type f -name '*.flat' -print | sort)
"$build_tools/aapt2" link -I "$android_jar" --manifest "$manifest" --min-sdk-version 26 --target-sdk-version 34 --version-code 1 --version-name 0.1.0-name-entry-test --java "$test_root/generated" -o "$test_root/resources.apk" "${resource_args[@]}"

javac -encoding UTF-8 --release 8 -classpath "$android_jar:$production/build/classes" -d "$test_root/classes" "$root/apps/android-native/tests/NativeViewRegressionActivity.java"
mapfile -t production_classes < <(find "$production/build/classes" -type f -name '*.class' -print | sort)
mapfile -t test_classes < <(find "$test_root/classes" -type f -name '*.class' -print | sort)
"$build_tools/d8" --lib "$android_jar" --min-api 26 --output "$test_root/dex" "${production_classes[@]}" "${test_classes[@]}"

unsigned="$test_root/unsigned.apk"
cp -- "$test_root/resources.apk" "$unsigned"
python3 - "$unsigned" "$test_root/dex/classes.dex" "$production/lib/x86_64/libmessenger_android.so" "$production/lib/arm64-v8a/libmessenger_android.so" "$production/messenger-native.apk" <<'PY'
import sys
import zipfile

archive_path, dex_path, x86_path, arm_path, production_apk = sys.argv[1:]
with zipfile.ZipFile(archive_path, "a") as archive:
    archive.write(dex_path, "classes.dex", compress_type=zipfile.ZIP_STORED)
    archive.write(x86_path, "lib/x86_64/libmessenger_android.so", compress_type=zipfile.ZIP_STORED)
    archive.write(arm_path, "lib/arm64-v8a/libmessenger_android.so", compress_type=zipfile.ZIP_STORED)
    with zipfile.ZipFile(production_apk) as production:
        archive.writestr("assets/registration-illustration.png", production.read("assets/registration-illustration.png"), compress_type=zipfile.ZIP_STORED)
PY

aligned="$test_root/aligned.apk"
"$build_tools/zipalign" -p -f 16 "$unsigned" "$aligned"
"$build_tools/zipalign" -c -p 16 "$aligned"
key="$root/.cache/native-android/debug.keystore"
test -f "$key" || { echo "debug keystore missing; run the production build first: $key" >&2; exit 1; }
out="$test_root/messenger-name-entry-test.apk"
"$build_tools/apksigner" sign --ks "$key" --ks-key-alias androiddebugkey --ks-pass pass:android --key-pass pass:android --out "$out" "$aligned"
"$build_tools/apksigner" verify --verbose "$out"
printf 'NAME_ENTRY_TEST_APK=%s\n' "$out"

if [[ ${3:-} == --run-pixel || ${3:-} == --run-empty-next ]]; then
python3 - "$sdk/platform-tools/adb" "$out" "$3" <<'PY'
import json
import os
import re
import subprocess
import sys
import time

adb, apk, route = sys.argv[1:]
empty_next = route == "--run-empty-next"
agent = os.environ.get("AGENT_DEVICE_CMD")
if not agent or not os.path.isfile(agent):
    raise AssertionError("Set AGENT_DEVICE_CMD to the bound command returned by device_open")
serial = "emulator-5554"
package = "org.messengpui.nativeapp"

def run(*args):
    return subprocess.check_output([adb, "-s", serial, *args], text=True, stderr=subprocess.STDOUT)

def permission_state():
    state = run("shell", "dumpsys", "package", package)
    matches = re.findall(r"android.permission.READ_CONTACTS: granted=(true|false), flags=\[([^]]*)\]", state)
    if len(matches) != 1 or matches[0][0] != "false":
        raise AssertionError("Contacts permission must remain ungranted: " + str(matches))
    return matches[0]

def device(*args):
    result = json.loads(subprocess.check_output([agent, *args, "--json"], text=True, stderr=subprocess.STDOUT))
    if not result.get("success"):
        raise AssertionError("agent-device failed: " + str(result))
    return result["data"]

def tree():
    return device("snapshot")

def wait_for(check, label):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(.2)
    raise AssertionError("Timed out waiting for " + label)

def logs():
    return run("logcat", "-d", "-s", "NativeViewRegression:I", "*:S")

if "Pixel_6" not in run("emu", "avd", "name").splitlines():
    raise AssertionError("Only the Pixel_6 AVD may run this test")
run("install", "-r", apk)
wait_for(lambda: bool(re.search(r"android.permission.READ_CONTACTS: granted=", run("shell", "dumpsys", "package", package))), "installed runtime permission state")
before = permission_state()
print("CONTACTS_PERMISSION_BEFORE=" + str(before))
run("logcat", "-c")
try:
    launch = ["open", package, "--activity", ".NativeViewRegressionActivity", "--launch-args=--ez", "--launch-args=name_entry", "--launch-args=true", "--no-test-ime", "--relaunch"]
    if empty_next:
        launch += ["--launch-args=--ez", "--launch-args=empty_name_next", "--launch-args=true"]
    device(*launch)
    def prompt_visible():
        nodes = tree()["nodes"]
        raw_texts = {node.get("label", "") for node in nodes}
        texts = {value.replace("’", "'") for value in raw_texts}
        visible = "Allow Messenger to access your contacts?" in texts and {"Allow", "Don't allow"}.issubset(texts) and any("permissioncontroller" in node.get("bundleId", "") for node in nodes)
        if visible:
            print("CONTACTS_PROMPT_RAW_TEXTS=" + repr(sorted(raw_texts)))
        return visible
    wait_for(prompt_visible, "Android contacts prompt with exact identity and actions")
    print("PASS native_contacts_prompt=true exact_copy=true allow_and_dont_allow=true")
    device("back", "--system")
    blank_ready = "READY blank_next=true" if empty_next else "READY name_entry=true"
    wait_for(lambda: blank_ready in logs() or "FAIL " in logs(), "blank focused name form after first system Back")
    if "FAIL " in logs():
        raise AssertionError(logs())
    snapshot = tree()
    fields = [node for node in snapshot["nodes"] if node.get("type") == "android.widget.EditText"]
    if len(fields) != 2 or any(node.get("value", "") for node in fields):
        raise AssertionError("Name form must have two empty fields; Activity READY independently verifies First focus")
    if snapshot.get("keyboard", {}).get("kind") != "absent":
        raise AssertionError("agent-device reports a visible or unmeasurable keyboard")
    if "mInputShown=false" not in run("shell", "dumpsys", "input_method"):
        raise AssertionError("Keyboard is visible after prompt dismissal")
    if permission_state() != before:
        raise AssertionError("First Back changed contacts permission state or flags")
    if empty_next:
        next_nodes = [node for node in snapshot["nodes"] if node.get("label") == "Next" and node.get("hittable")]
        if len(next_nodes) != 1:
            raise AssertionError("Expected exactly one actual Next control")
        device("press", "@" + next_nodes[0]["ref"])
        wait_for(lambda: "READY empty_next=true" in logs() or "FAIL " in logs(), "both-empty validation on the same name form")
        if "FAIL " in logs():
            raise AssertionError(logs())
        validation = tree()
        nodes = validation["nodes"]
        labels = {node.get("label", "") for node in nodes}
        expected = {"What's your name?", "Please enter your first and last name.", "Input First name is invalid.", "Input Last name is invalid.", "Next"}
        if not expected.issubset(labels):
            raise AssertionError("Exact blank-name validation UI missing: " + repr(expected - labels))
        fields = [node for node in nodes if node.get("type") == "android.widget.EditText"]
        if len(fields) != 2 or any(node.get("value", "") for node in fields):
            raise AssertionError("Empty Next changed or left the blank name form")
        if validation.get("keyboard", {}).get("kind") != "absent" or "mInputShown=false" not in run("shell", "dumpsys", "input_method"):
            raise AssertionError("Keyboard appeared after empty Next")
        if permission_state() != before:
            raise AssertionError("Empty Next changed contacts permission state or flags")
        print("PASS empty_next_taps=1 same_name_screen=true both_invalid=true exact_error=true ime_absent=true")
    device("back", "--system")
    wait_for(lambda: "PASS name_entry=true" in logs() or "FAIL " in logs(), "registration intro after second system Back")
    result = logs()
    if "FAIL " in result:
        raise AssertionError(result)
    if permission_state() != before:
        raise AssertionError("Contacts permission state or flags changed")
    print(result.strip())
    print("CONTACTS_PERMISSION_AFTER=" + str(permission_state()))
    print("PASS system_back_count=2 permission_state_unchanged=true contacts_data_untouched=true")
finally:
    device("close", package)
PY
elif [[ -n ${3:-} ]]; then
    echo 'third argument must be --run-pixel or --run-empty-next when device execution is requested' >&2
    exit 1
fi
