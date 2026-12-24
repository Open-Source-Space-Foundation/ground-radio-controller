#!/usr/bin/env bash
# Reflash any running GRC stick (RP2350 or STM32U575) over USB DFU with no
# button presses, on Linux or macOS.
#
#   scripts/remote-flash.sh --serial 291E95CA969699F2 --gds http://127.0.0.1:5051 \
#       --image proves_radio_stick_v2-rust.dfu.bin
#
# 1. Refuses if anything holds the stick's data port open (a pass may be on).
# 2. Sends CONFIRM_BOOT through the GDS on the stick's control port (--gds, its
#    web address) and refuses unless the stick answers with BootConfirmed. A
#    stick that cannot answer runs firmware from before the USB DFU bootloader:
#    TRIGGER_BOOTLOADER would leave it in ROM BOOTSEL, off the air.
# 3. Sends ARM_BOOTLOADER then TRIGGER_BOOTLOADER. The key is the serial's last
#    8 hex digits, so a GDS on another stick rejects all three commands.
# 4. Waits for the stick to enumerate in USB DFU mode (0028:0010) under the
#    same serial number.
# 5. Flashes the signed .dfu.bin image with dfu-util, waits for the new image
#    to swap and re-enumerate its control and data ports, and sends
#    CONFIRM_BOOT until the stick reports BootConfirmed. It exits non-zero if
#    no BootConfirmed arrives before the trial boot's 60 s deadline, since the
#    stick then rolls back to the previous image.
#
# --migrate FACTORY.uf2 moves an RP2350 stick still on a pre-DFU (ROM BOOTSEL)
# image to the DFU bootloader: it enters BOOTSEL the old way, loads the
# release's <board>-factory.uf2 with picotool, and checks that the stick then
# answers CONFIRM_BOOT. This is one-way: the stick can never be put back on
# BOOTSEL remotely. The GDS must load the new release's dictionary.json.
#
# --enter-only stops after step 4 (the bootloader's idle timeout returns to the
# active image automatically). --no-confirm skips CONFIRM_BOOT after the flash,
# so the stick rolls back within 60 s. --allow-busy skips the data port check.
# Needs curl, python3, dfu-util, and lsof or fuser; --migrate needs picotool 2.x.
set -euo pipefail

export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH

DFU_VID_PID="0028:0010"
GDS_URL=""
SERIAL=""
IMAGE=""
FACTORY=""
ENTER_ONLY=0
ALLOW_BUSY=0
NO_CONFIRM=0
TIMEOUT_S=60
# A trial boot rolls back 60 s after it starts; the ports come back a few
# seconds in, so stop resending CONFIRM_BOOT before the deadline passes.
CONFIRM_WINDOW_S="${GRC_CONFIRM_WINDOW_S:-50}"
PROBE_S=6
GDS_KEY="0xfeedcafe"
BOOT_CONFIRMED="ReferenceDeployment.bootloaderTrigger.BootConfirmed"
SERIAL_BY_ID="${GRC_SERIAL_BY_ID:-/dev/serial/by-id}"

usage() {
    sed -n '2,32p' "$0" | sed 's/^# \{0,1\}//'
    echo
    echo "Options: --serial SN --gds URL (both required)  --image FILE | --migrate FILE"
    echo "         --enter-only  --no-confirm  --allow-busy  --timeout SECONDS (default $TIMEOUT_S)"
    exit "${1:-0}"
}

while [ $# -gt 0 ]; do
    case "$1" in
    --serial) SERIAL="${2:?--serial needs a value}"; shift 2 ;;
    --image | --dfu) IMAGE="${2:?--image needs a value}"; shift 2 ;;
    --migrate) FACTORY="${2:?--migrate needs a value}"; shift 2 ;;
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
tools=(curl python3)
if [ -n "$FACTORY" ]; then
    [ -z "$IMAGE" ] && [ "$ENTER_ONLY" -eq 0 ] || die "--migrate takes no --image or --enter-only"
    [[ $FACTORY == *.uf2 && -f $FACTORY ]] || die "--migrate must name an existing <board>-factory.uf2"
    tools+=(picotool)
else
    if [ "$ENTER_ONLY" -eq 0 ]; then
        [ -f "$IMAGE" ] || die "--image must name an existing signed .dfu.bin file"
    fi
    tools+=(dfu-util)
fi
for tool in "${tools[@]}"; do
    command -v "$tool" >/dev/null || die "$tool not found on PATH"
done
if [ -n "$FACTORY" ]; then
    [[ $(picotool version 2>/dev/null) =~ picotool\ v([0-9]+) ]] && [ "${BASH_REMATCH[1]}" -ge 2 ] ||
        die "picotool 2.x is required (1.x has no --ser and no RP2350 support)"
fi
KEY="0x${SERIAL: -8}"

# Serial ports of the USB device with this serial number, control port first.
ports_of() {
    if [ "$(uname)" = Darwin ]; then
        ioreg -r -c IOUSBHostDevice -l -w0 | awk -v s="\"$SERIAL\"" '
            /<class IOUSBHostDevice/ { cur = 0 }
            /"USB Serial Number"/ { cur = index($0, s) > 0 }
            cur && /"IOCalloutDevice"/ { gsub(/.*= "|"/, ""); print }' | sort -u
    else
        compgen -G "$SERIAL_BY_ID/*_$SERIAL-if0[02]" | sort || true
    fi
}

running() {
    [ "$(ports_of | wc -l)" -eq 2 ]
}

in_dfu() {
    command -v dfu-util >/dev/null || return 1
    local found
    found=$(dfu-util -l 2>/dev/null) || return 1
    grep -Fq "[$DFU_VID_PID]" <<<"$found" && grep -Fq "serial=\"$SERIAL\"" <<<"$found"
}

# Whether the stick sits in RP2350 ROM BOOTSEL (2e8a:000f), which has no idle
# timeout: only a picotool reboot or a power cycle brings it back.
in_bootsel() {
    if command -v picotool >/dev/null; then
        picotool info --ser "$SERIAL" >/dev/null 2>&1
        return
    fi
    local dev
    for dev in /sys/bus/usb/devices/*; do
        [ "$(cat "$dev/idVendor" 2>/dev/null)" = 2e8a ] &&
            [ "$(cat "$dev/idProduct" 2>/dev/null)" = 000f ] &&
            [ "$(cat "$dev/serial" 2>/dev/null)" = "$SERIAL" ] && return 0
    done
    return 1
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

gds_get() {
    curl --fail -sS "$GDS_URL$1"
}

# The GDS's event id for BootConfirmed, empty if its dictionary has none.
boot_confirmed_id() {
    gds_get /dictionary/events | python3 -c '
import json, sys
events = json.load(sys.stdin)["dictionary"].values()
print(next((e["id"] for e in events if e.get("full_name") == sys.argv[1]), ""))
' "$BOOT_CONFIRMED"
}

# Sends CONFIRM_BOOT every 2 s for up to $1 seconds and succeeds once the
# stick's BootConfirmed event reaches the GDS. The GDS answers a command with
# HTTP 200 as soon as it queues it, and drops it while its port is closed, so
# only the event shows that the stick confirmed.
confirm_boot() {
    local deadline=$((SECONDS + $1)) id session
    id=$(boot_confirmed_id) || return 1
    [ -n "$id" ] || { echo "the GDS dictionary has no $BOOT_CONFIRMED" >&2; return 1; }
    session="remote-flash-$$-$RANDOM"
    gds_get "/events?session=$session" >/dev/null || return 1 # start reading from now
    while [ "$SECONDS" -lt "$deadline" ]; do
        send CONFIRM_BOOT 2>/dev/null || { echo "the GDS refused CONFIRM_BOOT" >&2; return 1; }
        for _ in 1 2; do
            sleep 1
            gds_get "/events?session=$session" 2>/dev/null | python3 -c '
import json, sys
history = json.load(sys.stdin)["history"]
sys.exit(not any(e.get("id") == int(sys.argv[1]) for e in history))
' "$id" && return 0
        done
    done
    return 1
}

# Boots a stick stranded in ROM BOOTSEL back into its old image.
leave_bootsel() {
    if command -v picotool >/dev/null && picotool reboot --ser "$SERIAL" >/dev/null &&
        wait_for "$SERIAL to boot its old image" running; then
        echo "$SERIAL was in ROM BOOTSEL; rebooted it into its old image"
        return 0
    fi
    echo "$SERIAL is stuck in ROM BOOTSEL (2e8a:000f). Bring it back with:" >&2
    echo "  picotool reboot --ser $SERIAL" >&2
    echo "or power-cycle it." >&2
    return 1
}

OLD_FIRMWARE="it runs firmware from before the USB DFU bootloader (GRC v3.0.0)"
MIGRATE_HINT="move it once with --migrate <board>-factory.uf2"

if [ "$(uname)" != Darwin ] && [ "$(id -u)" -ne 0 ]; then
    if [ -n "$FACTORY" ]; then
        rule='2e8a.*000f|picotool'
        what="RP2350 ROM BOOTSEL (2e8a:000f): picotool"
    else
        rule='0028.*0010|dfu-util'
        what="GRC USB DFU bootloader ($DFU_VID_PID): dfu-util"
    fi
    grep -qrsiE "$rule" /etc/udev/rules.d /lib/udev/rules.d /usr/lib/udev/rules.d ||
        die "no udev rule for the $what could not reach the stick"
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

check_data_port_free() {
    local ports data_port data_dev holders
    ports=$(ports_of)
    data_port=$(tail -1 <<<"$ports")
    data_dev=$(realpath "$data_port" 2>/dev/null || echo "$data_port")
    [ "$ALLOW_BUSY" -eq 1 ] && return
    holders=$(holders_of "$data_dev") || die "need lsof or fuser to check the data port (--allow-busy to skip)"
    [ -z "${holders// /}" ] ||
        die "data port $data_port is open (pid $holders); a pass may be running (--allow-busy to go ahead)"
}

if [ -n "$FACTORY" ]; then
    if in_bootsel; then
        echo "$SERIAL is already in ROM BOOTSEL"
    else
        in_dfu && die "$SERIAL is in USB DFU mode: it already has the DFU bootloader; use --image"
        running || die "$SERIAL is neither running (control and data port) nor in ROM BOOTSEL"
        check_data_port_free
        if confirm_boot "$PROBE_S" 2>/dev/null; then
            die "$SERIAL answered CONFIRM_BOOT: it already has the DFU bootloader; use --image"
        fi
        echo "entering ROM BOOTSEL on $SERIAL via $GDS_URL"
        send ARM_BOOTLOADER
        send TRIGGER_BOOTLOADER
        if ! wait_for "$SERIAL in ROM BOOTSEL" in_bootsel; then
            in_dfu && die "$SERIAL entered USB DFU mode instead: it already has the DFU bootloader; use --image"
            die "$SERIAL never reached ROM BOOTSEL; check the GDS events for BootloaderKeyRejected or BootloaderNotArmed"
        fi
    fi
    picotool load -v -x --ser "$SERIAL" "$FACTORY"
    wait_for "the control and data ports to return" running ||
        die "$SERIAL did not come back after loading $FACTORY; it may be in BOOTSEL or USB DFU mode"
    echo "$SERIAL ports are back at $(ports_of | head -1)"
    confirm_boot "$CONFIRM_WINDOW_S" ||
        die "$SERIAL came back but never answered CONFIRM_BOOT; check that the GDS loads the new release's dictionary.json"
    echo "$SERIAL migrated to the USB DFU bootloader and confirmed its boot"
    exit 0
fi

if in_dfu; then
    echo "$SERIAL is already in USB DFU mode"
elif in_bootsel; then
    leave_bootsel || exit 1
    die "$SERIAL was left in ROM BOOTSEL because $OLD_FIRMWARE; $MIGRATE_HINT"
else
    running || die "$SERIAL is neither running (control and data port) nor in DFU mode"
    check_data_port_free
    confirm_boot "$PROBE_S" ||
        die "$SERIAL did not answer CONFIRM_BOOT, so nothing was sent to reboot it. Either $OLD_FIRMWARE, and TRIGGER_BOOTLOADER would strand it in ROM BOOTSEL ($MIGRATE_HINT), or the GDS at $GDS_URL is not talking to it."
    echo "entering USB DFU on $SERIAL via $GDS_URL"
    send ARM_BOOTLOADER
    send TRIGGER_BOOTLOADER
    if ! wait_for "$SERIAL in USB DFU mode" in_dfu; then
        if in_bootsel; then
            leave_bootsel || exit 1
            die "$SERIAL rebooted into ROM BOOTSEL, not USB DFU: $OLD_FIRMWARE; $MIGRATE_HINT"
        fi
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
dfu-util -d "$DFU_VID_PID" -S "$SERIAL" -D "$IMAGE" 2>&1 | tee "$dfu_log"
if grep -Fq "dfuERROR" "$dfu_log"; then
    die "bootloader rejected $IMAGE (signature or flash verification failed)"
fi

wait_for "the control and data ports to return" running
echo "$SERIAL ports are back at $(ports_of | head -1)"

if [ "$NO_CONFIRM" -eq 1 ]; then
    echo "$SERIAL trial boot left unconfirmed; it rolls back within 60 s"
    exit 0
fi
confirm_boot "$CONFIRM_WINDOW_S" ||
    die "$SERIAL never reported BootConfirmed; it rolls back to the previous image 60 s after boot"
echo "$SERIAL trial boot confirmed (BootConfirmed received)"
