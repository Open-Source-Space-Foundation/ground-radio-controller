#!/usr/bin/env bash
# Reflash a running RP2350 GRC with no button presses, on Linux or macOS.
#
#   scripts/remote-flash.sh --serial 291E95CA969699F2 --gds http://127.0.0.1:5051 \
#       --uf2 proves_radio_stick_v2-rust.uf2
#
# 1. Refuses if anything holds the stick's data port open (a pass may be on).
# 2. Sends ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER then TRIGGER_BOOTLOADER through the
#    GDS on the stick's control port (--gds, its web address). The key is the
#    serial's last 8 hex digits, so a GDS on another stick rejects both.
# 3. Waits for the stick to show up in BOOTSEL with the same serial number.
# 4. Flashes the UF2 with picotool, verifies it, boots it, and waits for the
#    control port to come back.
#
# --enter-only stops after step 3; `picotool reboot --ser <serial>` boots the
# old image again from there. --allow-busy skips the data port check and
# --allow-any-image the check that the UF2 can itself be reflashed remotely.
# --check-image runs only that check, on --uf2, and needs no stick.
# Needs curl, picotool 2.x, python3, and lsof or fuser.
set -euo pipefail

export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH

GDS_URL=""
SERIAL=""
UF2=""
ENTER_ONLY=0
ALLOW_BUSY=0
ALLOW_ANY_IMAGE=0
CHECK_IMAGE=0
TIMEOUT_S=30
GDS_KEY="0xfeedcafe"
# Text compiled into every image that can enter BOOTSEL remotely (the
# EnteringBootloader event in F Prime, grc-rp2350's REMOTE_ENTRY_MARKER in Rust).
ENTRY_MARKER="Rebooting into the ROM USB bootloader"

usage() {
    sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
    echo
    echo "Options: --serial SN --gds URL (both required)  --uf2 FILE"
    echo "         --enter-only  --allow-busy  --allow-any-image  --check-image  --timeout SECONDS (default $TIMEOUT_S)"
    exit "${1:-0}"
}

while [ $# -gt 0 ]; do
    case "$1" in
    --serial) SERIAL="${2:?--serial needs a value}"; shift 2 ;;
    --uf2) UF2="${2:?--uf2 needs a value}"; shift 2 ;;
    --gds) GDS_URL="${2:?--gds needs a value}"; shift 2 ;;
    --timeout) TIMEOUT_S="${2:?--timeout needs a value}"; shift 2 ;;
    --enter-only) ENTER_ONLY=1; shift ;;
    --allow-busy) ALLOW_BUSY=1; shift ;;
    --allow-any-image) ALLOW_ANY_IMAGE=1; shift ;;
    --check-image) CHECK_IMAGE=1; shift ;;
    -h | --help) usage 0 ;;
    *) echo "unknown option: $1" >&2; usage 2 ;;
    esac
done

die() { echo "$*" >&2; exit 1; }

# Whether the UF2 can itself be reflashed remotely: its payload carries the
# remote BOOTSEL entry's marker text.
image_can_reenter() {
    python3 - "$1" "$ENTRY_MARKER" <<'EOF'
import struct, sys
data = open(sys.argv[1], "rb").read()
payload = b"".join(
    data[i + 32 : i + 32 + struct.unpack_from("<I", data, i + 16)[0]]
    for i in range(0, len(data) - 511, 512)
    if data[i : i + 8] == b"UF2\n\x57\x51\x5d\x9e"
)
sys.exit(sys.argv[2].encode() not in payload)
EOF
}

if [ "$CHECK_IMAGE" -eq 1 ]; then
    [ -f "$UF2" ] || die "--uf2 must name an existing file"
    image_can_reenter "$UF2" || die "$UF2 lacks the remote bootloader entry"
    echo "$UF2 can be reflashed remotely"
    exit 0
fi

[[ $SERIAL =~ ^[0-9A-F]{16}$ ]] || die "--serial must be the stick's 16 hex digit USB serial"
[ -n "$GDS_URL" ] || die "--gds is required (the GDS on this stick's control port)"
[[ $TIMEOUT_S =~ ^[0-9]+$ ]] || die "--timeout must be whole seconds"
if [ "$ENTER_ONLY" -eq 0 ]; then
    [ -f "$UF2" ] || die "--uf2 must name an existing file"
fi
for tool in curl picotool python3; do
    command -v "$tool" >/dev/null || die "$tool not found on PATH"
done
[[ $(picotool version 2>/dev/null) =~ picotool\ v([0-9]+) ]] && [ "${BASH_REMATCH[1]}" -ge 2 ] ||
    die "picotool 2.x is required (1.x has no --ser and no RP2350 support)"
KEY="0x${SERIAL: -8}"

# Serial ports of the USB device with this serial number, control port first.
# macOS names cu.* ports by USB location, so look them up in ioreg there.
ports_of() {
    if [ "$(uname)" = Darwin ]; then
        ioreg -r -c IOUSBHostDevice -l -w0 | awk -v s="\"$SERIAL\"" '
            /<class IOUSBHostDevice/ { cur = 0 }
            /"USB Serial Number"/ { cur = index($0, s) > 0 }
            cur && /"IOCalloutDevice"/ { gsub(/.*= "|"/, ""); print }' | sort -u
    else
        compgen -G "/dev/serial/by-id/*_$SERIAL-if0[02]" | sort || true
    fi
}

in_bootsel() {
    picotool info --ser "$SERIAL" >/dev/null 2>&1
}

wait_for() {
    local what="$1"
    shift
    local deadline=$((SECONDS + TIMEOUT_S))
    until "$@"; do
        if [ "$SECONDS" -ge "$deadline" ]; then
            echo "timed out after ${TIMEOUT_S}s waiting for $what" >&2
            return 1
        fi
        sleep 1
    done
}

send() {
    curl --fail -sS -X PUT \
        -H 'Content-Type: application/json' \
        -d "{\"key\": \"$GDS_KEY\", \"arguments\": [\"$KEY\"]}" \
        "$GDS_URL/commands/ReferenceDeployment.bootloaderTrigger.$1" >/dev/null
}

if [ "$(uname)" != Darwin ] && [ "$(id -u)" -ne 0 ] &&
    ! grep -qrsiE '2e8a.*000f|picotool' /etc/udev/rules.d /lib/udev/rules.d /usr/lib/udev/rules.d; then
    die "no udev rule for the RP2350 bootloader (2e8a:000f): picotool could not reach the stick in BOOTSEL"
fi

# Pids holding a device open; fails when neither lsof nor fuser exists.
holders_of() {
    if command -v lsof >/dev/null; then
        lsof -t "$1" 2>/dev/null || true
    elif command -v fuser >/dev/null; then
        fuser "$1" 2>/dev/null || true
    else
        return 1
    fi
}

if [ "$ENTER_ONLY" -eq 0 ] && [ "$ALLOW_ANY_IMAGE" -eq 0 ]; then
    image_can_reenter "$UF2" ||
        die "$UF2 lacks the remote bootloader entry; flashing it would need hands on the stick next time (--allow-any-image to flash anyway)"
fi

if in_bootsel; then
    echo "$SERIAL is already in BOOTSEL"
else
    ports=$(ports_of)
    [ "$(wc -l <<<"$ports")" -eq 2 ] || die "$SERIAL is neither running (control and data port) nor in BOOTSEL"
    data_port=$(tail -1 <<<"$ports")
    data_dev=$(realpath "$data_port" 2>/dev/null || echo "$data_port")
    if [ "$ALLOW_BUSY" -eq 0 ]; then
        holders=$(holders_of "$data_dev") || die "need lsof or fuser to check the data port (--allow-busy to skip)"
        [ -z "${holders// /}" ] ||
            die "data port $data_port is open (pid $holders); a pass may be running (--allow-busy to go ahead)"
    fi
    echo "entering BOOTSEL on $SERIAL via $GDS_URL"
    send ARM_BOOTLOADER
    send TRIGGER_BOOTLOADER
    if ! wait_for "$SERIAL in BOOTSEL" in_bootsel; then
        picotool info --ser "$SERIAL" || true
        die "$SERIAL never reached BOOTSEL; check the GDS events for BootloaderKeyRejected or BootloaderNotArmed"
    fi
    echo "$SERIAL is in BOOTSEL"
fi

if [ "$ENTER_ONLY" -eq 1 ]; then
    echo "left in BOOTSEL; boot the old image with: picotool reboot --ser $SERIAL"
    exit 0
fi

picotool load -v -x --ser "$SERIAL" "$UF2"

control_port_back() {
    [ -n "$(ports_of)" ]
}
wait_for "the control port to return" control_port_back
echo "$SERIAL control port is back at $(ports_of | head -1)"
