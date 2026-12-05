"""Signal quality, buffer headroom and rate-group load, for the autoresearch loop.

Not collected by `make test2`. Flash both sticks, then:

    make test2 PYTEST_TESTS=test/two-board/headroom_measure.py PT_ARGS="-s -q"

Stick one's telemetry is read after traffic. Each test prints `METRIC` lines.
"""

import time

from common import max_size_tc_frame

BURST_FRAMES = 16
SETTLE_S = 1.0


def _latest(api) -> dict[str, float]:
    """The last value of each channel stick one reported since the histories
    were cleared."""
    values = {}
    for item in api.get_telemetry_test_history().retrieve():
        values[item.get_template().get_full_name()] = item.get_val()
    return values


def _peaks(api) -> dict[str, float]:
    """The largest value of each channel since the histories were cleared. A
    queue depth is sampled by the flush, so a short peak can still be missed."""
    peaks: dict[str, float] = {}
    for item in api.get_telemetry_test_history().retrieve():
        name, value = item.get_template().get_full_name(), item.get_val()
        value = max(value) if isinstance(value, list) else value
        peaks[name] = max(peaks.get(name, value), value)
    return peaks


def _value(values: dict[str, float], suffix: str):
    """The channel whose full name ends in `suffix`, or "missing" if it never
    changed since the histories were cleared (channels report on change)."""
    return next((v for name, v in values.items() if name.endswith(suffix)), "missing")


def _counter(values: dict[str, float], suffix: str):
    """A counter channel: it reports on change and starts at zero after the
    reset, so no report means it stayed at zero."""
    value = _value(values, suffix)
    return 0 if value == "missing" else value


def _drain(port, count: int) -> None:
    port.timeout = 30.0
    port.read(count * len(max_size_tc_frame(0)))


def test_signal_at_fixed_attenuation(fprime_test_api, data_port_one, data_port_two):
    """RSSI and SNR stick one reports for frames from stick two."""
    fprime_test_api.clear_histories()
    for fill in range(4):
        sent = max_size_tc_frame(fill)
        data_port_two.write(sent)
        assert data_port_one.read(len(sent)) == sent
    time.sleep(SETTLE_S)
    values = _latest(fprime_test_api)
    print(f"METRIC rssi_dbm {_value(values, 'uhf.LastRssi')}")
    print(f"METRIC snr_db {_value(values, 'uhf.LastSnr')}")


def test_buffers_and_load_after_burst(fprime_test_api, data_port_one, data_port_two):
    """Peak buffer use and rate-group time on stick one while it relays a burst."""
    fprime_test_api.clear_histories()
    data_port_one.write(b"".join(max_size_tc_frame(n) for n in range(BURST_FRAMES)))
    _drain(data_port_two, BURST_FRAMES)
    time.sleep(SETTLE_S)
    values, peaks = _latest(fprime_test_api), _peaks(fprime_test_api)
    for name, metric in (
        ("uplinkComQueue.buffQueueDepth", "uplink_queue_depth_peak"),
        ("commsBufferManager.HiBuffs", "comms_buffers_peak"),
        ("rateGroup100Hz.RgMaxTime", "rg100_max_time_us"),
        ("rateGroup1Hz.RgMaxTime", "rg1_max_time_us"),
    ):
        print(f"METRIC {metric} {_value(peaks, name)}")
    for name, metric in (
        ("rateGroup100Hz.RgCycleSlips", "rg100_cycle_slips"),
        ("uhf.SendFailures", "send_failures"),
        ("commsBufferManager.NoBuffs", "comms_no_buffers"),
    ):
        print(f"METRIC {metric} {_counter(values, name)}")


def _dispatched(api) -> int:
    """CommandsDispatched as stick one last reported it, after telemetry settles."""
    time.sleep(2 * SETTLE_S)
    return _latest(api)["CdhCore.cmdDisp.CommandsDispatched"]


def test_telemetry_rate_and_drops(fprime_test_api, data_port_one):
    """Channel updates per second while commands run, and telemetry loss: the
    final CommandsDispatched must have risen by the commands sent. Telemetry is
    packetized about once a second, so updates coalesce; that is not a drop."""
    commands = 50
    fprime_test_api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=5)
    fprime_test_api.clear_histories()
    fprime_test_api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=5)
    before = _dispatched(fprime_test_api)
    fprime_test_api.clear_histories()
    start = time.monotonic()
    for _ in range(commands):
        fprime_test_api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=5)
    elapsed_s = time.monotonic() - start
    after = _dispatched(fprime_test_api)
    history = fprime_test_api.get_telemetry_test_history().retrieve()
    values = _latest(fprime_test_api)
    print(f"METRIC tlm_updates_per_s {len(history) / (elapsed_s + 2 * SETTLE_S):.1f}")
    print(f"METRIC tlm_lost_updates {commands - (after - before)}")
    print(f"METRIC events_dropped {_counter(values, 'events.EventsDropped')}")
