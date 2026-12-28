#!/usr/bin/env bash
# Builds the iOS app. Needs a Mac with Xcode 26, Rust and xcodegen.
#   build.sh device      an unsigned Generated/Pigeon.ipa, to be signed by whoever installs it
#   build.sh simulator   Generated/simulator-app/Pigeon.app, with a made-up inbox for screenshots
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
export IPHONEOS_DEPLOYMENT_TARGET=16.0
case ${1:-} in
    device) target=aarch64-apple-ios sdk=iphoneos config=Release features=() flags='' ;;
    simulator) target=aarch64-apple-ios-sim sdk=iphonesimulator config=Debug features=(--features demo-inbox) flags=DEMO ;;
    *) echo "Usage: build.sh device|simulator" >&2; exit 2 ;;
esac
cargo build --locked --release --manifest-path ../../Cargo.toml -p messenger-ios --target "$target" ${features[@]+"${features[@]}"}
mkdir -p "Generated/$1"
cp "../../target/$target/release/libpigeon.a" "Generated/$1/"
xcodegen generate --quiet
# Signing with "-" gives the simulator app a keychain. The device app is left unsigned.
if [[ $1 == device ]]; then signing=(CODE_SIGNING_ALLOWED=NO); else signing=(CODE_SIGN_IDENTITY=-); fi
if [[ $1 == device ]]; then what=(-target Pigeon build); else what=(-scheme Pigeon -destination "generic/platform=iOS Simulator" build-for-testing); fi
xcodebuild -quiet -project Pigeon.xcodeproj -configuration "$config" -sdk "$sdk" \
    SYMROOT="$PWD/Generated/products" OBJROOT="$PWD/Generated/objects" \
    SWIFT_ACTIVE_COMPILATION_CONDITIONS="$flags" CURRENT_PROJECT_VERSION="${BUILD_NUMBER:-1}" "${signing[@]}" "${what[@]}"
app="Generated/products/$config-$sdk/Pigeon.app"
if [[ $1 == device ]]; then
    rm -rf Generated/Payload Generated/Pigeon.ipa
    mkdir Generated/Payload
    cp -R "$app" Generated/Payload/
    (cd Generated && zip -qry Pigeon.ipa Payload && rm -rf Payload)
    ls -l Generated/Pigeon.ipa
else
    rm -rf Generated/simulator-app
    mkdir Generated/simulator-app
    cp -R "$app" Generated/simulator-app/
fi
