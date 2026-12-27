"""
These tests require that one board be connected to the PC.
"""

import statistics
import subprocess
import time

import bench
import pytest
from common import (
    BOOT_FREQUENCY_HZ,
    BOOT_SPREADING_FACTOR,
    MAX_LORA_DATA_FRAME_SIZE,
    TC_FRAME_OVERHEAD_SIZE,
    UPLINK_FRAME_BUFFERS,
    assert_no_warnings,
    assert_version_matches,
    max_size_tc_frame,
    tc_frame,
    tx_power_range_dbm,
    warm_restart,
)


def test_downlinks_telemetry(fprime_test_api, data_port_one):
    # Every TM frame on the control port is 1024 bytes, far more than one
    # CDC ACM transfer; a TX path that truncates frames leaves the GDS blind.
    # The channel may ride in the same frame as the command's events, so the
    # search starts before the command is sent.
    assert fprime_test_api.send_and_assert_telemetry(
        "CdhCore.cmdDisp.CMD_NO_OP",
        channels="CdhCore.cmdDisp.CommandsDispatched",
        timeout=5,
    )


def test_command_round_trip_is_fast(fprime_test_api, data_port_one):
    # About 0.12 s with the aggregator flushed at 100 Hz, 1.02 s at 1 Hz (#53).
    round_trips_s = []
    for _ in range(10):
        start = time.monotonic()
        fprime_test_api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=5)
        round_trips_s.append(time.monotonic() - start)

    assert statistics.median(round_trips_s) < 0.5


def test_rejects_oversized_tc_frame(fprime_test_api, data_port_one):
    oversized_frame = tc_frame(
        b"x" * (MAX_LORA_DATA_FRAME_SIZE - TC_FRAME_OVERHEAD_SIZE + 1)
    )
    assert len(oversized_frame) == MAX_LORA_DATA_FRAME_SIZE + 1

    data_port_one.write(oversized_frame)

    assert fprime_test_api.await_event(
        "ReferenceDeployment.dataFrameAccumulator.FrameDetectionSizeError",
        args=[len(oversized_frame)],
        timeout=2,
    )


def test_reports_no_frame_buffer_available(fprime_test_api, data_port_one):
    # One frame more than the uplink buffers, faster than LoRa sends them.
    data_port_one.write(max_size_tc_frame(ord("x")) * (UPLINK_FRAME_BUFFERS + 1))

    assert fprime_test_api.await_event(
        "ReferenceDeployment.dataFrameAccumulator.NoBufferAvailable", timeout=2
    )


def test_accepts_valid_tc_frames(fprime_test_api, data_port_one):
    data_port_one.write(tc_frame(b"payload"))
    time.sleep(1)

    assert_no_warnings(fprime_test_api)


def _bootloader_key(sticks):
    return int(sticks["one"].usb_serial[-8:], 16)


def test_bootloader_rejects_another_boards_key(fprime_test_api, data_port_one, sticks):
    fprime_test_api.send_command(
        "ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER",
        [_bootloader_key(sticks) ^ 1],
    )

    assert fprime_test_api.await_event(
        "ReferenceDeployment.bootloaderTrigger.BootloaderKeyRejected", timeout=2
    )


def test_set_freq_outside_the_band_is_rejected(fprime_test_api, data_port_one):
    fprime_test_api.send_command("ReferenceDeployment.uhf.SET_FREQ", [1])

    assert fprime_test_api.await_event(
        "CdhCore.cmdDisp.OpCodeError",
        args=[
            fprime_test_api.translate_command_name("ReferenceDeployment.uhf.SET_FREQ"),
            "VALIDATION_ERROR",
        ],
        timeout=2,
    )


def test_set_spreading_factor_is_accepted(fprime_test_api, data_port_one):
    # The stick boots at SF8, and the next test resets it.
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_SPREADING_FACTOR", [7], timeout=2
    )


def test_set_spreading_factor_outside_7_and_8_is_rejected(
    fprime_test_api, data_port_one
):
    fprime_test_api.send_command("ReferenceDeployment.uhf.SET_SPREADING_FACTOR", [9])

    assert fprime_test_api.await_event(
        "CdhCore.cmdDisp.OpCodeError",
        args=[
            fprime_test_api.translate_command_name(
                "ReferenceDeployment.uhf.SET_SPREADING_FACTOR"
            ),
            "VALIDATION_ERROR",
        ],
        timeout=2,
    )


# Each test ends at the top of the stick's range, the E22's boot power: a
# stick without a probe is not reset between tests, and the TxPower channel
# only goes out when the power changes.
def test_set_tx_power_reports_the_new_power(fprime_test_api, data_port_one, sticks):
    low, high = tx_power_range_dbm(sticks["one"])
    fprime_test_api.clear_histories()
    try:
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_TX_POWER", [low], timeout=2
        )
        assert fprime_test_api.await_event(
            "ReferenceDeployment.uhf.TxPower", args=[low], start=0, timeout=2
        )
        assert fprime_test_api.await_telemetry(
            "ReferenceDeployment.uhf.TxPower", value=low, start=0, timeout=2
        )
    finally:
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_TX_POWER", [high], timeout=2
        )


def test_get_tx_power_reads_back_the_power_set(fprime_test_api, data_port_one, sticks):
    low, high = tx_power_range_dbm(sticks["one"])
    try:
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_TX_POWER", [low], timeout=2
        )
        fprime_test_api.clear_histories()
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.GET_TX_POWER", timeout=2
        )
        assert fprime_test_api.await_event(
            "ReferenceDeployment.uhf.TxPower", args=[low], start=0, timeout=2
        )
    finally:
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_TX_POWER", [high], timeout=2
        )


def test_set_tx_power_above_every_range_is_rejected(fprime_test_api, data_port_one):
    fprime_test_api.send_command("ReferenceDeployment.uhf.SET_TX_POWER", [23])

    assert fprime_test_api.await_event(
        "CdhCore.cmdDisp.OpCodeError",
        args=[
            fprime_test_api.translate_command_name(
                "ReferenceDeployment.uhf.SET_TX_POWER"
            ),
            "VALIDATION_ERROR",
        ],
        timeout=2,
    )


def test_transmit_toggles_and_reports_state(fprime_test_api, data_port_one):
    fprime_test_api.clear_histories()
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.TRANSMIT", ["DISABLED"], timeout=2
    )
    assert fprime_test_api.await_event(
        "ReferenceDeployment.uhf.TransmitDisabled", start=0, timeout=2
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.TransmitState",
        value="DISABLED",
        start=0,
        timeout=2,
    )

    fprime_test_api.clear_histories()
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.TRANSMIT", ["ENABLED"], timeout=2
    )
    assert fprime_test_api.await_event(
        "ReferenceDeployment.uhf.TransmitEnabled", start=0, timeout=2
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.TransmitState",
        value="ENABLED",
        start=0,
        timeout=2,
    )


@pytest.mark.reboots
def test_transmit_boots_enabled_after_reset(fprime_test_api, sticks):
    one = sticks["one"]
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.TRANSMIT", ["DISABLED"], timeout=2
    )
    fprime_test_api.clear_histories()

    bench.reset(one)
    bench.wait_for_ports(one)

    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.TransmitState",
        value="ENABLED",
        start=0,
        timeout=10,
    )


def test_enter_bootloader_needs_arm(fprime_test_api, data_port_one, sticks):
    fprime_test_api.send_command(
        "ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER",
        [_bootloader_key(sticks)],
    )

    assert fprime_test_api.await_event(
        "ReferenceDeployment.bootloaderTrigger.BootloaderNotArmed", timeout=2
    )


def _enter_dfu(fprime_test_api, stick):
    key = int(stick.usb_serial[-8:], 16)
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER", [key]
    )
    fprime_test_api.send_command(
        "ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER", [key]
    )
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        if bench._in_dfu(stick):
            return
        time.sleep(0.5)
    pytest.fail(f"{stick.usb_serial} did not appear in USB DFU mode (0028:0010)")


@pytest.mark.reboots
def test_enter_bootloader_enumerates_usb_dfu(fprime_test_api, sticks):
    one = sticks["one"]
    _enter_dfu(fprime_test_api, one)
    bench.reset(one)
    bench.wait_for_ports(one)


@pytest.mark.reboots
def test_dfu_rejects_corrupted_signature(fprime_test_api, sticks, tmp_path):
    one = sticks["one"]
    orig, _new_ver, signed = _mutated_dfu_image(one, tmp_path)
    bad = bytearray(signed.read_bytes())
    bad[-1] ^= 0x01
    bad_path = tmp_path / "bad.dfu.bin"
    bad_path.write_bytes(bytes(bad))

    _enter_dfu(fprime_test_api, one)
    res = subprocess.run(
        ["dfu-util", "-d", "0028:0010", "-S", one.usb_serial, "-D", str(bad_path)],
        check=False,
        capture_output=True,
        text=True,
        timeout=60,
    )
    output = (res.stdout or "") + (res.stderr or "")
    assert res.returncode != 0 or "dfuERROR" in output, output
    # Bootloader must not mark the corrupted image for swap; reset returns to `orig`.
    bench.reset(one)
    _wait_for_gds(fprime_test_api, one)
    _assert_reported_version(fprime_test_api, orig)


def _mutated_dfu_image(stick: bench.Stick, tmp_path) -> tuple[str, str, object]:
    """Return `(orig_ver, new_ver, signed_path)` for a validly signed DFU image
    whose embedded `VERSION` string differs from the running build."""
    orig = bench.firmware_version(bench.elf(stick))
    first = "1" if orig[0] != "1" else "2"
    mutated = first + orig[1:]
    raw = bench.dfu_bin(stick).read_bytes()[:-64]
    assert orig.encode() in raw, "embedded version string not found in firmware binary"
    patched = tmp_path / "mutated.bin"
    signed = tmp_path / "mutated.dfu.bin"
    patched.write_bytes(raw.replace(orig.encode(), mutated.encode()))
    board = bench.board_name(stick)
    subprocess.run(
        [
            "python3",
            str(bench.ROOT / "scripts" / "sign-firmware.py"),
            "sign",
            "--dev",
            board,
            str(patched),
            str(signed),
        ],
        check=True,
    )
    return orig, mutated, signed


def _dfu_download(stick: bench.Stick, image_path) -> None:
    res = subprocess.run(
        ["dfu-util", "-d", "0028:0010", "-S", stick.usb_serial, "-D", str(image_path)],
        check=True,
        capture_output=True,
        text=True,
        timeout=60,
    )
    output = (res.stdout or "") + (res.stderr or "")
    assert "dfuERROR" not in output, output


def _wait_for_gds(fprime_test_api, stick: bench.Stick, timeout_s: float = 60.0) -> None:
    """Wait for `stick` to enumerate both USB ports and for the GDS to answer a NO_OP."""
    bench.wait_for_ports(stick, timeout_s=timeout_s)
    completed = fprime_test_api.get_event_pred(
        "cmdDisp.OpCodeCompleted",
        [fprime_test_api.translate_command_name("CdhCore.cmdDisp.CMD_NO_OP")],
    )
    assert any(
        fprime_test_api.send_and_await_event(
            "CdhCore.cmdDisp.CMD_NO_OP", events=completed, timeout=0.5
        )
        is not None
        for _ in range(20)
    ), f"stick {stick.role} answered no NO_OP after reboot"


def _assert_reported_version(fprime_test_api, expected: str) -> None:
    # Clear history after a reboot so TimeOrderHistory (sorted by stick uptime)
    # does not insert low-timestamp post-reboot events ahead of `start`.
    fprime_test_api.clear_histories()
    fprime_test_api.send_and_assert_command("CdhCore.version.VERSION", timeout=5)
    assert fprime_test_api.await_event(
        "CdhCore.version.FirmwareVersion",
        args=[expected],
        start=0,
        timeout=2,
    )


@pytest.mark.reboots
def test_dfu_updates_and_confirms_firmware(fprime_test_api, sticks, tmp_path):
    one = sticks["one"]
    key = _bootloader_key(sticks)
    orig, new_ver, signed = _mutated_dfu_image(one, tmp_path)

    _enter_dfu(fprime_test_api, one)
    try:
        _dfu_download(one, signed)
        _wait_for_gds(fprime_test_api, one)
        _assert_reported_version(fprime_test_api, new_ver)
        fprime_test_api.clear_histories()
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.bootloaderTrigger.CONFIRM_BOOT", [key], timeout=5
        )
        assert fprime_test_api.await_event(
            "ReferenceDeployment.bootloaderTrigger.BootConfirmed",
            start=0,
            timeout=2,
        )
        # Confirmed update must persist across a reset (no rollback).
        bench.reset(one)
        _wait_for_gds(fprime_test_api, one)
        _assert_reported_version(fprime_test_api, new_ver)
    finally:
        # Restore the original build so later version checks match bench.elf().
        if one.probe is not None:
            bench.flash(one)
        else:
            _enter_dfu(fprime_test_api, one)
            _dfu_download(one, bench.dfu_bin(one))
            _wait_for_gds(fprime_test_api, one)
            fprime_test_api.send_and_assert_command(
                "ReferenceDeployment.bootloaderTrigger.CONFIRM_BOOT", [key], timeout=5
            )
            _assert_reported_version(fprime_test_api, orig)


@pytest.mark.reboots
def test_unconfirmed_dfu_rolls_back_on_reset(fprime_test_api, sticks, tmp_path):
    one = sticks["one"]
    orig, new_ver, signed = _mutated_dfu_image(one, tmp_path)

    _enter_dfu(fprime_test_api, one)
    _dfu_download(one, signed)
    _wait_for_gds(fprime_test_api, one)
    _assert_reported_version(fprime_test_api, new_ver)

    # Reset without sending CONFIRM_BOOT: bootloader must roll back to `orig`.
    bench.reset(one)
    _wait_for_gds(fprime_test_api, one)
    _assert_reported_version(fprime_test_api, orig)


@pytest.mark.reboots
def test_restart_warm_reboots_and_restores_defaults(fprime_test_api, sticks):
    warm_restart(fprime_test_api, sticks["one"])

    assert fprime_test_api.await_event(
        "CdhCore.fatalHandler.Booted",
        args=[BOOT_FREQUENCY_HZ, BOOT_SPREADING_FACTOR],
        start=0,
        timeout=2,
    )


def test_version_command_reports_embedded_hash(fprime_test_api, data_port_one, sticks):
    assert_version_matches(fprime_test_api, sticks["one"])


@pytest.mark.reboots
def test_boot_version_event_is_emitted_after_reset(fprime_test_api, sticks):
    one = sticks["one"]
    expected = bench.firmware_version(bench.elf(one))
    fprime_test_api.clear_histories()

    bench.reset(one)
    bench.wait_for_ports(one)

    assert fprime_test_api.await_event(
        "CdhCore.version.BootVersion",
        args=[one.build, expected],
        start=0,
        timeout=10,
    )


def test_continuous_wave_times_out_automatically(fprime_test_api, data_port_one):
    tlm_start = fprime_test_api.get_telemetry_test_history().size()
    ev_start = fprime_test_api.get_event_test_history().size()
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.CONTINUOUS_WAVE", ["ON", 2], timeout=5
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.ContinuousWaveActive",
        value="ON",
        start=tlm_start,
        timeout=5,
    )
    assert fprime_test_api.await_event(
        "ReferenceDeployment.uhf.ContinuousWaveChanged",
        args=["OFF", 0],
        start=ev_start,
        timeout=5,
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.ContinuousWaveActive",
        value="OFF",
        start=tlm_start,
        timeout=5,
    )


def test_continuous_wave_stops_on_off_command(fprime_test_api, data_port_one):
    on_start = fprime_test_api.get_telemetry_test_history().size()
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.CONTINUOUS_WAVE", ["ON", 30], timeout=5
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.ContinuousWaveActive",
        value="ON",
        start=on_start,
        timeout=5,
    )
    off_start = fprime_test_api.get_telemetry_test_history().size()
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.CONTINUOUS_WAVE", ["OFF", 0], timeout=5
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.ContinuousWaveActive",
        value="OFF",
        start=off_start,
        timeout=5,
    )
