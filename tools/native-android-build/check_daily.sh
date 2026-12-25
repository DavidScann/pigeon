#!/usr/bin/env bash
# Offline Android release checks. Run from any directory. No device or account needed.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
if (( $# < 1 || $# > 2 )) || [[ ! $1 =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
    echo "Usage: bash tools/native-android-build/check_daily.sh NAME [PREVIOUS_BUILD_DIR]" >&2
    exit 2
fi
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" CARGO_TARGET_DIR="$PWD/target"
mkdir -p artifacts
exec 9>artifacts/android-build.lock
flock 9
out=artifacts/"$1"
previous=${2:-}
mkdir "$out"
git rev-parse HEAD > "$out/revision"
gate="$out/gate.log"
run_check() {
    printf '\n# %s\n' "$*" | tee -a "$gate"
    "$@" >>"$gate" 2>&1 || { tail -n 45 "$gate" | cut -c1-240; exit 1; }
}
run_check cargo test --locked --offline --workspace --exclude messenger-gpui --features messenger-android/host-jni --quiet
awk '/^test result: ok/ {p+=$4;f+=$6;i+=$8} END{print "Rust",p,"passed",f,"failed",i,"ignored"}' "$gate"
run_check python3 tests/test_native_android_build_manifest.py
run_check bash apps/android-native/tests/run_regressions.sh
run_check bash tests/run_web_session_regressions.sh
run_check python3 apps/android-native/tests/run_inbox_view_regressions.py
run_check bash apps/android-native/tests/run_inbox_regressions.sh
run_check python3 tools/native-android-build/test_registration_art.py
run_check python3 tools/native-android-build/test_verify.py
run_check python3 tools/live-check/test_shape_report.py
run_check bash tests/run_session_regressions.sh
run_check bash tests/run_session_recovery_regressions.sh
run_check bash apps/android-native/tests/run_login_regressions.sh
run_check python3 apps/android-native/tests/run_navigation_regressions.py
run_check python3 apps/android-native/tests/run_recycling_regressions.py
run_check bash apps/android-native/tests/run_sqlite_backend_regressions.sh
run_check bash apps/android-native/tests/run_stateful_backend_regressions.sh
run_check bash apps/android-native/tests/run_viewport_regressions.sh
grep -E 'ViewTest:|StateTest:|ControllerTest:' "$gate"
echo "All suites passed"
for abi in x86_64 arm64-v8a armeabi-v7a; do
    mkdir "$out/$abi"
    # Optional seed, moved to save room. Cargo still rebuilds and relinks the current checkout.
    if [[ -n $previous && -d "$previous/$abi/cargo" ]]; then
        mv "$previous/$abi/cargo" "$out/$abi/"
    fi
    python3 tools/native-android-build/build.py --abi "$abi" --output "$out/$abi" >"$out/$abi.log" 2>&1 \
        || { tail -n 25 "$out/$abi.log" | cut -c1-240; exit 1; }
    sha256sum "$out/$abi/messenger-native.apk"
done
python3 tools/native-android-build/verify.py "$out"
python3 apps/android-native/tests/build_inbox_demo.py --production "$out/x86_64" --output "$out/fixture" --chat \
    >"$out/fixture.log" 2>&1 || { tail -n 25 "$out/fixture.log" | cut -c1-240; exit 1; }
tail -n 1 "$out/fixture.log"
test "$(cat "$out/revision")" = "$(git rev-parse HEAD)"
# Only the newest checked build is kept. The logs, manifests and revision of the one before stay.
if [[ $previous =~ ^artifacts/[a-zA-Z0-9][a-zA-Z0-9._-]*/?$ && -f $previous/gate.log && ! $previous -ef $out ]]; then
    for abi in x86_64 arm64-v8a armeabi-v7a; do
        rm -rf -- "$previous/$abi/build" "$previous/$abi/lib" "$previous/$abi"/messenger-native.apk{,.idsig}
    done
    rm -rf -- "$previous/fixture"
    echo "Removed the previous build in $previous"
fi
