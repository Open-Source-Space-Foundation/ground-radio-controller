#!/usr/bin/env bash
# Reflash any running GRC stick (RP2350 or STM32U575) over USB DFU with no
# button presses, on Linux or macOS.
#
#   scripts/remote-flash.sh --serial 291E95CA969699F2 --gds http://127.0.0.1:5051 \
#       --image proves_radio_stick_v2-rust.dfu.bin
#
# 1. Refuses if anything holds the stick's data port open (a pass may be on).
# 2. Sends ARM_BOOTLOADER then TRIGGER_BOOTLOADER through the GDS on the
#    stick's control port (--gds, its web address). The key is the serial's
#    last 8 hex digits, so a GDS on another stick rejects both.
# 3. Waits for the stick to enumerate in USB DFU mode (0028:0010) under the
#    same serial number.
# 4. Flashes the signed .dfu.bin image with dfu-util, waits for the new image
#    to swap and re-enumerate its control and data ports, and sends
#    CONFIRM_BOOT(key) so the bootloader commits the trial boot.
#
# --enter-only stops after step 3 (the bootloader's idle timeout returns to the
# active image automatically). --no-confirm skips CONFIRM_BOOT so the next
# reset rolls back. --allow-busy skips the data port check.
# Needs curl, dfu-util, and lsof or fuser.
set -euo pipefail

export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH

DFU_VID_PID="0028:0010"
GDS_URL=""
SERIAL=""
IMAGE=""
ENTER_ONLY=0
ALLOW_BUSY=0
NO_CONFIRM=0
TIMEOUT_S=60
GDS_KEY="0xfeedcafe"

usage() {
    sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
    echo
    echo "Options: --serial SN --gds URL (both required)  --image FILE"
    echo "         --enter-only  --no-confirm  --allow-busy  --timeout SECONDS (default $TIMEOUT_S)"
    exit "${1:-0}"
}

while [ $# -gt 0 ]; do
    case "$1" in
    --serial) SERIAL="${2:?--serial needs a value}"; shift 2 ;;
    --image | --dfu) IMAGE="${2:?--image needs a value}"; shift 2 ;;
    --gds) GDS_URL="${2:?--gds needs a value}"; shift 2 ;;
    --timeout) TIMEOUT_S="${2:?--timeout needs a value}"; shift 2 ;;
    --enter-only) ENTER_ONLY=1; shift ;;
    --no-confirm) NO_CONFIRM=1; shift ;;
    --allow-busy) ALLOW_BUSY=1; shift ;;
    -h | --help) usage 0 ;;
    *) echo "unknown option: $1" >&2; usage 2 ;;
    esac
done

die() { echo "$*" >&2; exit 1; }

[[ $SERIAL =~ ^[0-9A-F]{16,32}$ ]] || die "--serial must be 16-32 uppercase hex digits"
[ -n "$GDS_URL" ] || die "--gds is required (the GDS on this stick's control port)"
[[ $TIMEOUT_S =~ ^[0-9]+$ ]] || die "--timeout must be whole seconds"
if [ "$ENTER_ONLY" -eq 0 ]; then
    [ -f "$IMAGE" ] || die "--image must name an existing signed .dfu.bin file"
fi
for tool in curl dfu-util; do
    command -v "$tool" >/dev/null || die "$tool not found on PATH"
done
KEY="0x${SERIAL: -8}"

# Serial ports of the USB device with this serial number, control port first.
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

in_dfu() {
    dfu-util -l 2>/dev/null | grep -Fq "[$DFU_VID_PID]" &&
        dfu-util -l 2>/dev/null | grep -Fq "serial=\"$SERIAL\""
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
    ! grep -qrsiE '0028.*0010|dfu-util' /etc/udev/rules.d /lib/udev/rules.d /usr/lib/udev/rules.d; then
    die "no udev rule for the GRC USB DFU bootloader ($DFU_VID_PID): dfu-util could not reach the stick"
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

if in_dfu; then
    echo "$SERIAL is already in USB DFU mode"
else
    ports=$(ports_of)
    [ "$(wc -l <<<"$ports")" -eq 2 ] || die "$SERIAL is neither running (control and data port) nor in DFU mode"
    data_port=$(tail -1 <<<"$ports")
    data_dev=$(realpath "$data_port" 2>/dev/null || echo "$data_port")
    if [ "$ALLOW_BUSY" -eq 0 ]; then
        holders=$(holders_of "$data_dev") || die "need lsof or fuser to check the data port (--allow-busy to skip)"
        [ -z "${holders// /}" ] ||
            die "data port $data_port is open (pid $holders); a pass may be running (--allow-busy to go ahead)"
    fi
    echo "entering USB DFU on $SERIAL via $GDS_URL"
    send ARM_BOOTLOADER
    send TRIGGER_BOOTLOADER
    if ! wait_for "$SERIAL in USB DFU mode" in_dfu; then
        dfu-util -l || true
        die "$SERIAL never reached USB DFU mode; check GDS events for BootloaderKeyRejected or BootloaderNotArmed"
    fi
    echo "$SERIAL is in USB DFU mode"
fi

if [ "$ENTER_ONLY" -eq 1 ]; then
    echo "left in USB DFU mode; bootloader idle timeout will reboot to active firmware"
    exit 0
fi

dfu_log=$(mktemp)
trap 'rm -f "$dfu_log"' EXIT
dfu-util -d "$DFU_VID_PID" -S "$SERIAL" -R -D "$IMAGE" 2>&1 | tee "$dfu_log"
if grep -Fq "DFU Status:" "$dfu_log"; then
    die "bootloader rejected $IMAGE (signature or flash verification failed)"
fi

control_port_back() {
    [ "$(ports_of | wc -l)" -eq 2 ]
}
wait_for "the control and data ports to return" control_port_back
echo "$SERIAL ports are back at $(ports_of | head -1)"

if [ "$NO_CONFIRM" -eq 0 ]; then
    # Wait briefly for the GDS to reconnect to the reopened control port.
    confirm_sent() {
        send CONFIRM_BOOT 2>/dev/null
    }
    wait_for "CONFIRM_BOOT to be accepted" confirm_sent
    echo "$SERIAL trial boot confirmed"
fi
