#!/usr/bin/env python3
"""Trims a full F Prime topology dictionary to the items the Rust stick keeps.

    scripts/trim-dictionary.py FULL.json TRIMMED.json     write the subset
    scripts/trim-dictionary.py --check FULL.json TRIMMED.json   verify it

The kept ids come from research/rust-spike/featureset-review.md (section 3).
Every kept item has the same id, name, arguments and severity as in the full
dictionary, so the HIL tests' names stay valid and the GDS decodes the stick
unchanged. The script fails if a kept id is missing from the full dictionary.
"""

import json
import sys

COMMANDS = {
    0x1000000,  # CdhCore.cmdDisp.CMD_NO_OP
    0x10017009,  # ReferenceDeployment.uhf.SET_FREQ
    0x1001E000,  # ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER
    0x1001E001,  # ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER
}
EVENTS = {
    0x1000001,  # cmdDisp.OpCodeDispatched
    0x1000002,  # cmdDisp.OpCodeCompleted
    0x1000003,  # cmdDisp.OpCodeError
    0x1000004,  # cmdDisp.MalformedCommand
    0x1000005,  # cmdDisp.InvalidCommand
    0x1000007,  # cmdDisp.NoOpReceived
    0x1001A000,  # dataFrameAccumulator.NoBufferAvailable
    0x1001A001,  # dataFrameAccumulator.FrameDetectionSizeError
    0x1001E000,  # bootloaderTrigger.BootloaderArmed
    0x1001E001,  # bootloaderTrigger.KeyRejected
    0x1001E002,  # bootloaderTrigger.BootloaderNotArmed
    0x1001E003,  # bootloaderTrigger.EnteringBootloader
    0x1001E004,  # bootloaderTrigger.BootloaderUnsupported
    0x10017000,  # uhf.ConfigurationFailed
    0x10017001,  # uhf.SendFailed
    0x10017002,  # uhf.AllocationFailed
}
CHANNELS = {
    0x1000000,  # cmdDisp.CommandsDispatched
    0x10004001,  # uplinkComQueue.buffQueueDepth
    0x10017000,  # uhf.BytesReceived
    0x10017001,  # uhf.BytesSent
    0x10017002,  # uhf.SendFailures
    0x10017003,  # uhf.LastRssi
    0x10017004,  # uhf.LastSnr
}
# Events and channels share ids across components only by the instance base id,
# so an id alone is unambiguous within each list. The ids above are the ones in
# the dictionary of the v2 image; instance ids differ per list.


def trimmed(full: dict) -> dict:
    out = dict(full)
    out["commands"] = [c for c in full["commands"] if c["opcode"] in COMMANDS]
    # Events: the cmdDisp ids and the instance ids are unique across instances
    # except the ComCcsds frame accumulator, whose ids (0x2001xxxx) are not kept.
    out["events"] = [e for e in full["events"] if e["id"] in EVENTS]
    out["telemetryChannels"] = [
        t for t in full["telemetryChannels"] if t["id"] in CHANNELS
    ]
    out["parameters"] = []
    out["records"] = []
    out["containers"] = []
    out["telemetryPacketSets"] = []
    for kept, wanted, key in (
        (out["commands"], COMMANDS, "opcode"),
        (out["events"], EVENTS, "id"),
        (out["telemetryChannels"], CHANNELS, "id"),
    ):
        missing = wanted - {item[key] for item in kept}
        if missing:
            raise SystemExit(
                f"not in the full dictionary: {sorted(hex(m) for m in missing)}"
            )
    return out


def main(argv: list[str]) -> int:
    check = argv[1:2] == ["--check"]
    full_path, out_path = argv[2:4] if check else argv[1:3]
    with open(full_path, encoding="utf-8") as handle:
        want = trimmed(json.load(handle))
    text = json.dumps(want, indent=2, sort_keys=False) + "\n"
    if check:
        with open(out_path, encoding="utf-8") as handle:
            if handle.read() != text:
                print(f"{out_path} is not the trim of {full_path}", file=sys.stderr)
                return 1
        return 0
    with open(out_path, "w", encoding="utf-8") as handle:
        handle.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
