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
#    TRIGGER_BOOTLOADER would leave it in ROM BOOTSEL, off the air. Then reads
#    its firmware version with VERSION.
# 3. Sends ARM_BOOTLOADER then TRIGGER_BOOTLOADER. The key is the serial's last
#    8 hex digits, so a GDS on another stick rejects all three commands.
# 4. Waits for the stick to enumerate in USB DFU mode (0028:0010) under the
#    same serial number.
# 5. Flashes the signed .dfu.bin image with dfu-util, waits for the new image
#    to swap and re-enumerate its control and data ports, and sends
#    CONFIRM_BOOT until the stick reports BootConfirmed. It then reads VERSION
#    again and succeeds only if the version changed (or equals
#    --expect-version), since a new image that resets before it confirms is
#    rolled back, and the old image answers CONFIRM_BOOT too.
#
# --migrate FACTORY.uf2 moves an RP2350 stick still on a pre-DFU (ROM BOOTSEL)
# image to the DFU bootloader: it checks the stick's board against the file
# name <board>-factory.uf2, enters BOOTSEL the old way, loads the image with
# picotool, and checks that the stick then answers CONFIRM_BOOT. This is
# one-way: the bootloader and its public key cannot be changed remotely
# afterwards. It refuses images whose bootloader carries a dev key or a
# v3.0.0 production key (exposed in the v3.0.0 release build, issue #128).
# --assume-board BOARD stands in for firmware that does not report its board.
#
# --enter-only stops after step 4 (the bootloader's idle timeout returns to the
# active image automatically). --no-confirm skips CONFIRM_BOOT after the flash,
# so the stick rolls back within 60 s; a run in that window confirms the
# pending trial image in its step 2. --allow-busy skips the data port check.
# Needs curl, python3, dfu-util, and lsof or fuser; --migrate needs picotool 2.x.
#
# Exit status: 0 done, 2 bad usage, 3 refused before sending anything that
# reboots the stick, 1 failed after the stick was rebooted.
set -euo pipefail

export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH

DFU_VID_PID="0028:0010"
GDS_URL=""
SERIAL=""
IMAGE=""
FACTORY=""
EXPECT_VERSION=""
ASSUME_BOARD=""
ENTER_ONLY=0
ALLOW_BUSY=0
NO_CONFIRM=0
TIMEOUT_S=60
# A trial boot rolls back 60 s after it starts, which is a little after
# dfu-util exits, so stop resending CONFIRM_BOOT before then.
CONFIRM_WINDOW_S="${GRC_CONFIRM_WINDOW_S:-50}"
PROBE_S=6
GDS_KEY="0xfeedcafe"
TRIGGER="ReferenceDeployment.bootloaderTrigger"
SERIAL_BY_ID="${GRC_SERIAL_BY_ID:-/dev/serial/by-id}"
# Bootloader public keys that must never reach a field stick: the dev keys
# (keys/dev, derived from a public string) and the v3.0.0 production keys.
REVOKED_KEYS="
71cd6c761e359e5d6e5793c9b09ef65b1a8a3a927e255244d78c393cb77dc4e1 dev v1
1013b6c5e733cfaaabf70332b9c9de465d225be7b7369442ce61ae569d87a371 dev v2
7e96d9eb534cb64e289d873c212491c66a6802585c975cc085ba8f8013bebbb3 dev v3
be15ca14d4d041c47ccfe83662c84235cfd717842d1db4cdac6d26c010f4a224 dev v5e
6b80db4e7c267868dde52d46a0c03183545868896d72d1e2eb40e7bb2668c013 v3.0.0 prod v1
ef98d63e7b0b01d40eb6d1f5f03d9076b55a175c4a74baee4d82bcce3f481b9c v3.0.0 prod v2
521020deebe22a5ef1567aa0c01d8154e0a51032cc6bd637cea58efe4e2ecd82 v3.0.0 prod v3
36c6d0014dfde2882b95eb8f341f2a66bab2156df547e3872e637de3e519b749 v3.0.0 prod v5e
"

usage() {
    sed -n '2,42p' "$0" | sed 's/^# \{0,1\}//'
    echo
    echo "Options: --serial SN --gds URL (both required)  --image FILE | --migrate FILE"
    echo "         --expect-version HASH  --assume-board BOARD  --enter-only  --no-confirm"
    echo "         --allow-busy  --timeout SECONDS (default $TIMEOUT_S)"
    exit "${1:-0}"
}

while [ $# -gt 0 ]; do
    case "$1" in
    --serial) SERIAL="${2:?--serial needs a value}"; shift 2 ;;
    --image | --dfu) IMAGE="${2:?--image needs a value}"; shift 2 ;;
    --migrate) FACTORY="${2:?--migrate needs a value}"; shift 2 ;;
    --expect-version) EXPECT_VERSION="${2:?--expect-version needs a value}"; shift 2 ;;
    --assume-board) ASSUME_BOARD="${2:?--assume-board needs a value}"; shift 2 ;;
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
refuse() { echo "$*" >&2; exit 3; }
bad_usage() { echo "$*" >&2; exit 2; }

[[ $SERIAL =~ ^[0-9A-F]{16,32}$ ]] || bad_usage "--serial must be 16-32 uppercase hex digits"
[ -n "$GDS_URL" ] || bad_usage "--gds is required (the GDS on this stick's control port)"
[[ $TIMEOUT_S =~ ^[0-9]+$ ]] || bad_usage "--timeout must be whole seconds"
tools=(curl python3)
if [ -n "$FACTORY" ]; then
    [ -z "$IMAGE" ] && [ "$ENTER_ONLY" -eq 0 ] || bad_usage "--migrate takes no --image or --enter-only"
    [[ $(basename "$FACTORY") =~ ^([A-Za-z0-9_]+)-factory\.uf2$ && -f $FACTORY ]] ||
        bad_usage "--migrate must name an existing <board>-factory.uf2"
    BOARD="${BASH_REMATCH[1]}"
    tools+=(picotool)
else
    if [ "$ENTER_ONLY" -eq 0 ]; then
        [ -f "$IMAGE" ] || bad_usage "--image must name an existing signed .dfu.bin file"
    fi
    tools+=(dfu-util)
fi
for tool in "${tools[@]}"; do
    command -v "$tool" >/dev/null || refuse "$tool not found on PATH"
done
if [ -n "$FACTORY" ]; then
    [[ $(picotool version 2>/dev/null) =~ picotool\ v([0-9]+) ]] && [ "${BASH_REMATCH[1]}" -ge 2 ] ||
        refuse "picotool 2.x is required (1.x has no --ser and no RP2350 support)"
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
        local port # not compgen: Nix's non-interactive bash lacks it
        for port in "$SERIAL_BY_ID"/*_"$SERIAL"-if0[02]; do
            [ -e "$port" ] && echo "$port"
        done | sort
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
# timeout: only a picotool reboot or a power cycle brings it back. sysfs needs
# no USB permissions; picotool covers macOS.
in_bootsel() {
    local dev
    for dev in /sys/bus/usb/devices/*; do
        [ "$(cat "$dev/idVendor" 2>/dev/null)" = 2e8a ] &&
            [ "$(cat "$dev/idProduct" 2>/dev/null)" = 000f ] &&
            [ "$(cat "$dev/serial" 2>/dev/null)" = "$SERIAL" ] && return 0
    done
    command -v picotool >/dev/null && picotool info --ser "$SERIAL" >/dev/null 2>&1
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

# Sends the GDS command $1 with the JSON argument list $2.
send() {
    curl --fail -sS -X PUT \
        -H 'Content-Type: application/json' \
        -d "{\"key\": \"$GDS_KEY\", \"arguments\": $2}" \
        "$GDS_URL/commands/$1" >/dev/null
}

gds_get() {
    curl --fail -sS "$GDS_URL$1"
}

# The GDS's id for event $1, empty if its dictionary has none.
event_id() {
    gds_get /dictionary/events | python3 -c '
import json, sys
events = json.load(sys.stdin)["dictionary"].values()
print(next((e["id"] for e in events if e.get("full_name") == sys.argv[1]), ""))
' "$1"
}

# Sends command $1 (JSON arguments $2) every 2 s for up to $4 seconds until
# event $3 reaches the GDS, then prints that event's text. The GDS answers a
# command with HTTP 200 as soon as it queues it, and drops it while its port
# is closed, so only the stick's event shows that the stick acted on it.
request() {
    local command="$1" args="$2" event="$3" deadline=$((SECONDS + $4)) id session
    id=$(event_id "$event") || { echo "the GDS at $GDS_URL does not answer" >&2; return 1; }
    [ -n "$id" ] || { echo "the GDS dictionary has no $event" >&2; return 1; }
    session="remote-flash-$$-$RANDOM"
    gds_get "/events?session=$session" >/dev/null || return 1 # start reading from now
    while [ "$SECONDS" -lt "$deadline" ]; do
        send "$command" "$args" 2>/dev/null || { echo "the GDS refused $command" >&2; return 1; }
        for _ in 1 2; do
            sleep 1
            gds_get "/events?session=$session" 2>/dev/null | python3 -c '
import json, sys
history = json.load(sys.stdin)["history"]
text = [e["display_text"] for e in history if e.get("id") == int(sys.argv[1])]
print(text[0]) if text else sys.exit(1)
' "$id" && return 0
        done
    done
    echo "no $event from $SERIAL within $4 s" >&2
    return 1
}

confirm_boot() {
    request "$TRIGGER.CONFIRM_BOOT" "[\"$KEY\"]" "$TRIGGER.BootConfirmed" "$1" >/dev/null
}

firmware_version() {
    local text
    text=$(request CdhCore.version.VERSION "[]" CdhCore.version.FirmwareVersion "$PROBE_S") || return 1
    echo "${text#firmware=}"
}

board_name() {
    local text
    text=$(request CdhCore.version.VERSION "[]" CdhCore.version.BoardName "$PROBE_S") || return 1
    echo "${text#board=}"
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

# The revoked bootloader keys found in UF2 file $1, one line each.
revoked_keys_in() {
    python3 - "$1" "$REVOKED_KEYS" <<'EOF'
import struct, sys
data = open(sys.argv[1], "rb").read()
payload = b"".join(
    data[i + 32 : i + 32 + struct.unpack_from("<I", data, i + 16)[0]]
    for i in range(0, len(data) - 511, 512)
    if data[i : i + 8] == b"UF2\n\x57\x51\x5d\x9e"
)
for line in sys.argv[2].strip().splitlines():
    key, name = line.split(" ", 1)
    if bytes.fromhex(key) in payload:
        print(name)
EOF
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
        refuse "no udev rule for the $what could not reach the stick"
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
    holders=$(holders_of "$data_dev") || refuse "need lsof or fuser to check the data port (--allow-busy to skip)"
    [ -z "${holders// /}" ] ||
        refuse "data port $data_port is open (pid $holders); a pass may be running (--allow-busy to go ahead)"
}

# Where a stick that did not come back sits, and what to run next.
report_lost() {
    if in_bootsel; then
        die "$SERIAL is in ROM BOOTSEL: run --migrate again to load the image, or boot its old image with: picotool reboot --ser $SERIAL"
    elif in_dfu; then
        die "$SERIAL is in USB DFU mode: it has the DFU bootloader; flash it with --image within its 90 s idle timeout"
    fi
    die "$SERIAL is neither running, in ROM BOOTSEL, nor in USB DFU mode; power-cycle it"
}

if [ -n "$FACTORY" ]; then
    revoked=$(revoked_keys_in "$FACTORY")
    [ -z "$revoked" ] ||
        refuse "$FACTORY carries a revoked bootloader key ($revoked); a migrated stick would keep it for good (see issue #128)"
    if in_bootsel; then
        echo "$SERIAL is already in ROM BOOTSEL"
    else
        in_dfu && refuse "$SERIAL is in USB DFU mode: it already has the DFU bootloader; use --image"
        running || refuse "$SERIAL is neither running (control and data port) nor in ROM BOOTSEL"
        check_data_port_free
        [ -n "$(event_id "$TRIGGER.BootConfirmed")" ] ||
            refuse "the GDS at $GDS_URL must load the new release's dictionary.json (it has no BootConfirmed)"
        if confirm_boot "$PROBE_S"; then
            refuse "$SERIAL answered CONFIRM_BOOT: it already has the DFU bootloader; use --image"
        fi
        stick_board=$(board_name) || stick_board="$ASSUME_BOARD"
        [ -n "$stick_board" ] ||
            refuse "$SERIAL did not report its board; pass --assume-board BOARD if you are sure it is $BOARD"
        [ "$stick_board" = "$BOARD" ] || refuse "$SERIAL is a $stick_board, not a $BOARD"
        echo "entering ROM BOOTSEL on $SERIAL via $GDS_URL"
        send "$TRIGGER.ARM_BOOTLOADER" "[\"$KEY\"]"
        send "$TRIGGER.TRIGGER_BOOTLOADER" "[\"$KEY\"]"
        if ! wait_for "$SERIAL in ROM BOOTSEL" in_bootsel; then
            in_dfu && die "$SERIAL entered USB DFU mode instead: it already has the DFU bootloader; use --image"
            die "$SERIAL never reached ROM BOOTSEL; check the GDS events for BootloaderKeyRejected or BootloaderNotArmed"
        fi
    fi
    picotool load -v -x --ser "$SERIAL" "$FACTORY" || report_lost
    wait_for "the control and data ports to return" running || report_lost
    echo "$SERIAL ports are back at $(ports_of | head -1)"
    confirm_boot "$CONFIRM_WINDOW_S" ||
        die "$SERIAL came back but never answered CONFIRM_BOOT; check that the GDS loads the new release's dictionary.json"
    echo "$SERIAL migrated to the USB DFU bootloader and confirmed its boot"
    exit 0
fi

old_version=""
if in_dfu; then
    echo "$SERIAL is already in USB DFU mode"
elif in_bootsel; then
    leave_bootsel || exit 1
    die "$SERIAL was left in ROM BOOTSEL because $OLD_FIRMWARE; $MIGRATE_HINT"
else
    running || refuse "$SERIAL is neither running (control and data port) nor in DFU mode"
    check_data_port_free
    confirm_boot "$PROBE_S" ||
        refuse "$SERIAL did not answer CONFIRM_BOOT, so nothing was sent to reboot it. Either $OLD_FIRMWARE, and TRIGGER_BOOTLOADER would strand it in ROM BOOTSEL ($MIGRATE_HINT), or the GDS at $GDS_URL is not talking to it."
    old_version=$(firmware_version) || refuse "$SERIAL did not report its firmware version"
    echo "entering USB DFU on $SERIAL (firmware $old_version) via $GDS_URL"
    send "$TRIGGER.ARM_BOOTLOADER" "[\"$KEY\"]"
    send "$TRIGGER.TRIGGER_BOOTLOADER" "[\"$KEY\"]"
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
confirm_deadline=$((SECONDS + CONFIRM_WINDOW_S))

wait_for "the control and data ports to return" running
echo "$SERIAL ports are back at $(ports_of | head -1)"

if [ "$NO_CONFIRM" -eq 1 ]; then
    echo "$SERIAL trial boot left unconfirmed; it rolls back within 60 s"
    exit 0
fi
confirm_boot $((confirm_deadline - SECONDS)) ||
    die "$SERIAL never reported BootConfirmed; it rolls back to the previous image 60 s after boot"
new_version=$(firmware_version) || die "$SERIAL confirmed a boot but did not report its firmware version"
if [ -n "$EXPECT_VERSION" ]; then
    [ "$new_version" = "$EXPECT_VERSION" ] ||
        die "$SERIAL runs $new_version, not $EXPECT_VERSION: the new image did not stay"
elif [ "$new_version" = "$old_version" ]; then
    die "$SERIAL still runs $old_version: the new image rolled back (pass --expect-version to reflash the same version)"
fi
echo "$SERIAL runs $new_version; trial boot confirmed (BootConfirmed received)"
