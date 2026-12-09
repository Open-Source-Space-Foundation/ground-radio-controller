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
    max_size_tc_frame,
    tc_frame,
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


@pytest.mark.family("stm32")
def test_enter_bootloader_unsupported_off_rp2350(
    fprime_test_api, data_port_one, sticks
):
    key = _bootloader_key(sticks)
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER", [key]
    )
    fprime_test_api.send_command(
        "ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER", [key]
    )

    assert fprime_test_api.await_event(
        "ReferenceDeployment.bootloaderTrigger.BootloaderUnsupported", timeout=2
    )


@pytest.mark.family("rp2350")
@pytest.mark.reboots
def test_enter_bootloader_reboots_into_bootsel(fprime_test_api, data_port_one, sticks):
    serial = sticks["one"].usb_serial
    key = _bootloader_key(sticks)
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER", [key]
    )
    fprime_test_api.send_command(
        "ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER", [key]
    )

    deadline = time.monotonic() + 10
    in_bootsel = False
    while not in_bootsel and time.monotonic() < deadline:
        info = subprocess.run(
            ["picotool", "info", "--ser", serial],
            check=False,  # a non-zero exit is the answer: not in BOOTSEL yet
            capture_output=True,
            timeout=5,
        )
        in_bootsel = info.returncode == 0
        time.sleep(0.5)
    assert in_bootsel, f"{serial} did not appear in BOOTSEL"
    # Boot the image again, for the tests that follow.
    subprocess.run(
        ["picotool", "reboot", "--ser", serial],
        check=True,
        capture_output=True,
        timeout=30,
    )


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
    one = sticks["one"]
    expected = bench.firmware_version(bench.elf(one))
    start_ev = fprime_test_api.get_event_test_history().size()
    start_tlm = fprime_test_api.get_telemetry_test_history().size()

    fprime_test_api.send_and_assert_command("CdhCore.version.VERSION", timeout=5)

    assert fprime_test_api.await_event(
        "CdhCore.version.FirmwareVersion",
        args=[expected],
        start=start_ev,
        timeout=2,
    )
    assert fprime_test_api.await_event(
        "CdhCore.version.BoardName",
        args=[one.build],
        start=start_ev,
        timeout=2,
    )
    assert fprime_test_api.await_telemetry(
        "CdhCore.version.FirmwareVersion",
        value=expected,
        start=start_tlm,
        timeout=2,
    )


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
