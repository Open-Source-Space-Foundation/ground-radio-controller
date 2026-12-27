"""These tests require two flashed boards connected to the PC."""

import statistics
import struct
import time

import pytest
from common import (
    BOOT_FREQUENCY_HZ,
    BOOT_SPREADING_FACTOR,
    MAX_FRAME_AIRTIME_S,
    UPLINK_FRAME_BUFFERS,
    assert_no_warnings,
    assert_tx_timeout_recovers,
    assert_version_matches,
    command_peer,
    max_size_tc_frame,
    restart_and_reopen,
    set_peer_spreading_factor,
    tc_frame,
    tx_power_range_dbm,
)

PASS_FREQUENCY_HZ = 437425000
FAIL_FREQUENCY_HZ = 437435000
ALTERNATE_FRAME_IDS = ((0x45, 3), (0x46, 4))
# Reading a burst of max-size frames takes about 0.7 s a frame, and the data
# ports' own 2 s read limit covers the whole read, so a drain gets longer.
DRAIN_TIMEOUT_S = UPLINK_FRAME_BUFFERS * 2.0
# More max-size frames than stick one's 2 KiB USB TX ring holds.
UNREAD_FRAME_COUNT = 10


def test_link_one_to_two_one_packet(fprime_test_api, data_port_one, data_port_two):
    try:
        sent = tc_frame(b"one-packet")
        data_port_one.write(sent)

        received = data_port_two.read(len(sent))
        assert received == sent, "Timed out waiting for data from board two"
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_one_to_two_max_size_frame(fprime_test_api, data_port_one, data_port_two):
    # A max-size frame is several CDC ACM transfers long on its way to the host.
    try:
        sent = max_size_tc_frame(0x11)
        data_port_one.write(sent)

        assert data_port_two.read(len(sent)) == sent
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_two_to_one_max_size_frame(fprime_test_api, data_port_one, data_port_two):
    try:
        sent = max_size_tc_frame(0x22)
        data_port_two.write(sent)

        assert data_port_one.read(len(sent)) == sent
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_recovers_after_unread_data_port(
    fprime_test_api, data_port_one, data_port_two
):
    # With no host reading, stick one must drop frames rather than stall its
    # downlink for good.
    data_port_one.close()
    for fill in range(UNREAD_FRAME_COUNT):
        data_port_two.write(max_size_tc_frame(fill))
        time.sleep(MAX_FRAME_AIRTIME_S)
    data_port_one.open()

    fresh = max_size_tc_frame(0xFF)
    data_port_two.write(fresh)

    # Frames stick one held while unread may arrive first.
    received = data_port_one.read_until(
        fresh, size=len(fresh) * (UNREAD_FRAME_COUNT + 1)
    )
    assert received.endswith(fresh)


def test_link_one_to_two_back_to_back_packets(data_port_one, data_port_two):
    packets = [tc_frame(f"back-to-back-{i}".encode()) for i in range(4)]

    for first, second in zip(packets[::2], packets[1::2]):
        data_port_one.write(first + second)
        assert data_port_two.read(len(first)) == first
        assert data_port_two.read(len(second)) == second


def test_link_delivers_gds_command_burst(fprime_test_api, data_port_one, data_port_two):
    # GDS writes a test fixture's commands back to back; every frame must go out
    # without waiting for a later write.
    try:
        packets = [tc_frame(f"burst-{i}".encode()) for i in range(3)]
        for packet in packets:
            data_port_one.write(packet)
        for packet in packets:
            assert data_port_two.read(len(packet)) == packet
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_allows_different_scids_and_vcids(
    fprime_test_api, data_port_one, data_port_two
):
    try:
        for index, (scid, vcid) in enumerate(ALTERNATE_FRAME_IDS):
            sent = tc_frame(f"alternate-ids-{index}".encode(), scid=scid, vcid=vcid)
            data_port_one.write(sent)

            received = data_port_two.read(len(sent))
            assert received == sent, "Timed out waiting for data from board two"
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_delivers_burst_that_fills_uplink_buffers(data_port_one, data_port_two):
    sent = [max_size_tc_frame(fill) for fill in range(UPLINK_FRAME_BUFFERS)]

    data_port_one.write(b"".join(sent))

    assert [data_port_two.read(len(frame)) for frame in sent] == sent


def test_link_recovers_after_frame_buffer_exhaustion(data_port_one, data_port_two):
    frame = max_size_tc_frame(ord("x"))
    data_port_one.write(frame * (UPLINK_FRAME_BUFFERS + 1))
    # The stick relays UPLINK_FRAME_BUFFERS of them and drops the rest. Waiting
    # for those to land lasts as long as the drain does, at any link speed.
    data_port_two.timeout = DRAIN_TIMEOUT_S
    assert data_port_two.read(UPLINK_FRAME_BUFFERS * len(frame)) == (
        frame * UPLINK_FRAME_BUFFERS
    )

    fresh = max_size_tc_frame(0xFF)
    data_port_one.write(fresh)

    assert data_port_two.read(len(fresh)) == fresh


def test_link_drops_unframed_bytes(fprime_test_api, data_port_one, data_port_two):
    try:
        packets = [tc_frame(b"first"), tc_frame(b"second")]
        received_packets = []

        sent = b"junk-before" + packets[0] + b"junk-between"
        assert data_port_one.write(sent) == len(sent)
        received_packets.append(data_port_two.read(len(packets[0])))

        assert data_port_one.write(packets[1]) == len(packets[1])
        received_packets.append(data_port_two.read(len(packets[1])))

        assert received_packets == packets, (
            f"Expected {len(packets)} framed packets from board two, "
            f"received {sum(received == expected for received, expected in zip(received_packets, packets))}"
        )
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_survives_valid_freq_change(fprime_test_api, data_port_one, data_port_two):
    sent = tc_frame(b"freq-ok")

    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_FREQ",
        [BOOT_FREQUENCY_HZ],
        timeout=2,
    )
    try:
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_FREQ",
            [PASS_FREQUENCY_HZ],
            timeout=2,
        )
        data_port_one.write(sent)

        received = data_port_two.read(len(sent))
        assert received == sent, (
            "Timed out waiting for data from board two after frequency change"
        )
    finally:
        assert_no_warnings(fprime_test_api)
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_FREQ",
            [BOOT_FREQUENCY_HZ],
            timeout=2,
        )


def test_link_breaks_after_mismatched_spreading_factor(
    fprime_test_api, data_port_one, data_port_two
):
    sent = tc_frame(b"sf-bad")

    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_SPREADING_FACTOR", [7], timeout=2
    )
    try:
        data_port_one.write(sent)

        received = data_port_two.read(len(sent))
        assert received != sent, (
            "Unexpectedly received payload across mismatched spreading factors"
        )
    finally:
        assert_no_warnings(fprime_test_api)
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_SPREADING_FACTOR", [8], timeout=2
        )


def test_link_breaks_after_mismatched_freq(
    fprime_test_api, data_port_one, data_port_two
):
    sent = tc_frame(b"freq-bad")

    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_FREQ",
        [BOOT_FREQUENCY_HZ],
        timeout=2,
    )
    try:
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_FREQ",
            [FAIL_FREQUENCY_HZ],
            timeout=2,
        )
        data_port_one.write(sent)

        received = data_port_two.read(len(sent))
        assert received != sent, (
            "Unexpectedly received payload across mismatched frequencies"
        )
    finally:
        assert_no_warnings(fprime_test_api)
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_FREQ",
            [BOOT_FREQUENCY_HZ],
            timeout=2,
        )


def test_receive_only_drops_uplink_allows_downlink_and_resumes(
    fprime_test_api, data_port_one, data_port_two
):
    sent = tc_frame(b"rx-only-uplink")
    downlink = tc_frame(b"rx-only-downlink")

    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.TRANSMIT", ["DISABLED"], timeout=2
    )
    tx_disabled = True
    try:
        fprime_test_api.clear_histories()
        data_port_one.write(sent)

        assert fprime_test_api.await_event(
            "ReferenceDeployment.uhf.TransmitDropped", start=0, timeout=2
        )
        assert data_port_two.read(len(sent)) == b""
        bytes_sent_updates = [
            item.get_val()
            for item in fprime_test_api.get_telemetry_test_history().retrieve()
            if item.get_template().get_full_name()
            == "ReferenceDeployment.uhf.BytesSent"
        ]
        assert not bytes_sent_updates

        data_port_two.write(downlink)
        assert data_port_one.read(len(downlink)) == downlink

        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.TRANSMIT", ["ENABLED"], timeout=2
        )
        tx_disabled = False

        data_port_one.write(sent)
        assert data_port_two.read(len(sent)) == sent
    finally:
        if tx_disabled:
            fprime_test_api.send_and_assert_command(
                "ReferenceDeployment.uhf.TRANSMIT", ["ENABLED"], timeout=2
            )


@pytest.mark.reboots
def test_restart_restores_boot_link_defaults(
    fprime_test_api, data_port_one, data_port_two, sticks
):
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_SPREADING_FACTOR", [7], timeout=2
    )
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_FREQ", [FAIL_FREQUENCY_HZ], timeout=2
    )

    restart_and_reopen(fprime_test_api, sticks["one"], data_port_one)

    sent = tc_frame(b"after-restart")
    data_port_one.write(sent)

    assert data_port_two.read(len(sent)) == sent


def test_uplink_queue_overflow_and_flush(fprime_test_api, data_port_one, data_port_two):
    overflow_start = fprime_test_api.get_event_test_history().size()
    data_port_one.write(max_size_tc_frame(ord("x")) * (UPLINK_FRAME_BUFFERS + 2))

    assert fprime_test_api.await_event(
        "ReferenceDeployment.uplinkComQueue.QueueOverflow",
        start=overflow_start,
        timeout=2,
    )

    flush_start = fprime_test_api.get_event_test_history().size()
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uplinkComQueue.FLUSH", timeout=2
    )
    flushed = fprime_test_api.await_event(
        "ReferenceDeployment.uplinkComQueue.QueueFlushed",
        start=flush_start,
        timeout=2,
    )
    assert flushed is not None
    assert flushed.get_args()[0].val > 0

    fresh = max_size_tc_frame(0xA5)
    data_port_one.write(fresh)
    data_port_two.timeout = 5.0
    received = data_port_two.read_until(fresh, size=len(fresh) * 4)
    assert received.endswith(fresh)


def test_send_failure_reports_timeout_and_recovers(
    fprime_test_api, data_port_one, data_port_two, sticks
):
    assert_tx_timeout_recovers(
        fprime_test_api, data_port_one, data_port_two, sticks["one"]
    )


def _rssi_heard_from_two(fprime_test_api, data_port_one, data_port_two, label):
    """The median LastRssi stick one reports for three frames from stick two.
    LastRssi goes out on change only, so the latest value in the history is
    the one the last frame left; with none yet, it never changed."""
    rssis = []
    for i in range(3):
        sent = tc_frame(f"{label}-{i}".encode())
        data_port_two.write(sent)
        assert data_port_one.read(len(sent)) == sent
        time.sleep(0.5)
        heard = [
            ch.get_val()
            for ch in fprime_test_api.get_telemetry_test_history().retrieve()
            if ch.template.get_full_name() == "ReferenceDeployment.uhf.LastRssi"
        ]
        assert heard or rssis, "stick one reported no LastRssi"
        rssis.append(heard[-1] if heard else rssis[-1])
    return statistics.median(rssis)


def test_tx_power_changes_the_rssi_the_other_stick_hears(
    fprime_test_api, data_port_one, data_port_two, sticks
):
    """SET_TX_POWER changes what goes on the air, not only what is reported:
    stick one hears stick two at least 10 dB louder at the top of its range
    than at the bottom (a 31 dB step on the E22, 15 dB on the v1)."""
    two = sticks["two"]
    low, high = tx_power_range_dbm(two)
    opcode = fprime_test_api.translate_command_name(
        "ReferenceDeployment.uhf.SET_TX_POWER"
    )

    def set_power(dbm):
        command_peer(two, opcode, struct.pack(">b", dbm), f"SET_TX_POWER({dbm})")

    try:
        set_power(low)
        quiet = _rssi_heard_from_two(
            fprime_test_api, data_port_one, data_port_two, "low"
        )
        set_power(high)
        loud = _rssi_heard_from_two(
            fprime_test_api, data_port_one, data_port_two, "high"
        )
        assert loud - quiet >= 10, f"RSSI {quiet} dBm at {low} dBm, {loud} at {high}"
    finally:
        # A stick without a probe is not reset between tests: end it at the
        # top of its range, the E22's boot power.
        set_power(high)
        assert_no_warnings(fprime_test_api)


def test_continuous_wave_holds_uplink_and_resumes_link(
    fprime_test_api, data_port_one, data_port_two
):
    try:
        ev_start = fprime_test_api.get_event_test_history().size()
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.CONTINUOUS_WAVE", ["ON", 2], timeout=5
        )
        held = tc_frame(b"held-during-cw")
        data_port_one.write(held)

        assert fprime_test_api.await_event(
            "ReferenceDeployment.uhf.ContinuousWaveChanged",
            args=["OFF", 0],
            start=ev_start,
            timeout=5,
        )
        data_port_two.timeout = 5.0
        assert data_port_two.read(len(held)) == held

        down = tc_frame(b"after-cw-down")
        data_port_two.write(down)
        assert data_port_one.read(len(down)) == down
    finally:
        assert_no_warnings(fprime_test_api)


@pytest.mark.reboots
def test_ops_contract_pass_sequence(
    fprime_test_api, data_port_one, data_port_two, sticks
):
    """Replay the station-pass control-port contract against a real stick pair."""
    one = sticks["one"]
    two = sticks["two"]
    sf_opcode = fprime_test_api.translate_command_name(
        "ReferenceDeployment.uhf.SET_SPREADING_FACTOR"
    )
    peer_on_sf7 = False

    try:
        assert_version_matches(fprime_test_api, one)

        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.TRANSMIT", ["ENABLED"], timeout=2
        )

        set_peer_spreading_factor(two, sf_opcode, 7)
        peer_on_sf7 = True
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_SPREADING_FACTOR", [7], timeout=2
        )
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_FREQ", [PASS_FREQUENCY_HZ], timeout=2
        )

        burst = [tc_frame(f"ops-pass-{i}".encode()) for i in range(3)]
        for frame in burst:
            data_port_one.write(frame)
        for frame in burst:
            assert data_port_two.read(len(frame)) == frame

        assert_tx_timeout_recovers(fprime_test_api, data_port_one, data_port_two, one)

        restart_and_reopen(fprime_test_api, one, data_port_one)
        assert fprime_test_api.await_event(
            "CdhCore.fatalHandler.Booted",
            args=[BOOT_FREQUENCY_HZ, BOOT_SPREADING_FACTOR],
            start=0,
            timeout=2,
        )

        set_peer_spreading_factor(two, sf_opcode, BOOT_SPREADING_FACTOR)
        peer_on_sf7 = False
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_SPREADING_FACTOR",
            [BOOT_SPREADING_FACTOR],
            timeout=2,
        )
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.SET_FREQ", [BOOT_FREQUENCY_HZ], timeout=2
        )
        fprime_test_api.send_and_assert_command(
            "ReferenceDeployment.uhf.TRANSMIT", ["ENABLED"], timeout=2
        )

        up = tc_frame(b"ops-post-restart-up")
        data_port_one.write(up)
        assert data_port_two.read(len(up)) == up
        down = tc_frame(b"ops-post-restart-down")
        data_port_two.write(down)
        assert data_port_one.read(len(down)) == down
    finally:
        if peer_on_sf7:
            set_peer_spreading_factor(two, sf_opcode, BOOT_SPREADING_FACTOR)
