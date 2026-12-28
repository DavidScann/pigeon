#!/usr/bin/env bash
# An isolated Windows test PC. Only the two CDs and its own disk are visible.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
state=$(realpath -m ../../.cache/windows/vm)
firmware=${OVMF_DIR:-/usr/share/edk2/x64}
mkdir -p "$state/tpm"
exec 9>"$state/lock"
flock -n 9 || { echo "The Windows test PC is in use" >&2; exit 1; }
extra=()
case ${1:-run} in
    check) extra=(-S -display none -qmp stdio) ;;
    install)
        iso=$(realpath -e "${2:?Pass a Windows 11 ISO}")
        [[ -f "$iso" ]] || exit 1
        extra=(-drive "file=$iso,media=cdrom,readonly=on,format=raw,index=2" -boot once=d)
        ;;
    run)
        [[ -f "$state/pc.qcow2" ]] || { echo "First run vm.sh install /path/to/windows.iso" >&2; exit 1; }
        ;;
    *) echo "usage: $0 check | install windows.iso | run" >&2; exit 2 ;;
esac

# Transfer a read-only snapshot of both builds. The guest has no access to the checkout.
if [[ ${1:-run} == run ]]; then
    export PIGEON_STAGE_PARENT
    PIGEON_STAGE_PARENT=$(mktemp -d)
    trap 'rm -rf -- "$PIGEON_STAGE_PARENT"' EXIT
    app=$(windows/build.sh | sed -n "1p")
    tests=$(windows/build.sh test | tail -1)
    genisoimage -quiet -J -joliet-long -R -V PIGEON -o "$state/build.iso" -graft-points \
        "Pigeon=$(dirname "$app")" "Tests=$(dirname "$tests")"
    rm -rf -- "$PIGEON_STAGE_PARENT"
    trap - EXIT
    extra=(-drive "file=$state/build.iso,media=cdrom,readonly=on,format=raw,index=2")
fi
cd "$state"
if [[ ${1:-run} == install && ! -f pc.qcow2 ]]; then
    qemu-img create -f qcow2 pc.qcow2 80G
fi
if [[ ${1:-run} == check ]]; then
    extra+=(-drive file=null-co://,format=raw,if=ide,index=0)
else
    extra+=(-drive file=pc.qcow2,format=qcow2,if=ide,index=0 -display gtk)
fi
[[ -f vars.fd ]] || cp "$firmware/OVMF_VARS.4m.fd" vars.fd
swtpm socket --tpm2 --tpmstate dir=tpm --ctrl type=unixio,path=tpm.sock --terminate &
tpm=$!
trap 'kill "$tpm" 2>/dev/null || true' EXIT
for i in {1..100}; do [[ -S tpm.sock ]] && break; sleep .05; done
pc=(qemu-system-x86_64 -name 'Pigeon Windows' -machine q35,accel=kvm -cpu host -smp 4 -m 4096
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$firmware/OVMF_CODE.4m.fd"
    -drive if=pflash,unit=1,format=raw,file=vars.fd
    -chardev socket,id=tpm,path=tpm.sock -tpmdev emulator,id=tpm0,chardev=tpm -device tpm-crb,tpmdev=tpm0
    -nic none -vga std -device qemu-xhci -device usb-tablet
    -audiodev driver=none,id=silent -device ich9-intel-hda -device hda-duplex,audiodev=silent)
if [[ ${1:-run} == check ]]; then
    printf '%s\n' '{"execute":"qmp_capabilities"}' '{"execute":"query-kvm"}' '{"execute":"quit"}' | "${pc[@]}" "${extra[@]}"
else
    "${pc[@]}" "${extra[@]}"
fi
