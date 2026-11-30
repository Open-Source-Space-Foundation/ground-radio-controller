"""These tests require two flashed boards connected to the PC."""

import time

from common import MAX_LORA_DATA_FRAME_SIZE, assert_no_warnings, max_size_tc_frame

LONG_FRAME_COUNT = 64
PING_PONG_EXCHANGE_COUNT = 32
PING_PONG_EXCHANGE_MAX_SECONDS = 60.0
# Issue #29 stopped uplink after about 600 frames of a run; this takes ~20 min.
SOAK_FRAME_COUNT = 1000


def test_link_one_to_two_sustained_uplink(
    fprime_test_api, data_port_one, data_port_two
):
    """Issue #29: one failed LoRa send stopped all uplink. Keep stick one's
    radio sending back to back, the next frame always queued behind the one
    on the air, and check that every frame arrives."""
    frames = [max_size_tc_frame(number % 256) for number in range(SOAK_FRAME_COUNT)]
    try:
        data_port_one.write(frames[0])
        for number, frame in enumerate(frames):
            if number + 1 < len(frames):
                data_port_one.write(frames[number + 1])
            assert data_port_two.read(len(frame)) == frame, (
                f"frame {number} of {len(frames)} did not arrive at stick two"
            )
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_one_to_two_64_max_tc_frames(
    fprime_test_api, data_port_one, data_port_two
):
    try:
        frames = [
            max_size_tc_frame(frame_number) for frame_number in range(LONG_FRAME_COUNT)
        ]
        sent = b"".join(frames)
        received = b""

        for frame in frames:
            data_port_one.write(frame)
            received += data_port_two.read_all()
            # A 252-byte LoRa packet has about 902ms time-on-air according to
            # Semtech calculator at SF8/125 kHz/CR 4/5
            time.sleep(1.0)
        received += data_port_two.read(len(sent) - len(received))

        assert received == sent, (
            f"Expected {len(frames)} packets from board two, "
            f"received {len(received) / MAX_LORA_DATA_FRAME_SIZE:g}"
        )
    finally:
        assert_no_warnings(fprime_test_api)


def test_link_two_to_one_64_max_tc_frames(
    fprime_test_api, data_port_one, data_port_two
):
    try:
        frames = [
            max_size_tc_frame(frame_number) for frame_number in range(LONG_FRAME_COUNT)
        ]
        sent = b"".join(frames)
        received = b""

        for frame in frames:
            data_port_two.write(frame)
            received += data_port_one.read_all()
            # See comment in one-to-two test
            time.sleep(1.0)

        received += data_port_one.read(len(sent) - len(received))

        assert received == sent, (
            f"Expected {len(frames)} packets from board one, "
            f"received {len(received) / MAX_LORA_DATA_FRAME_SIZE:g}"
        )
    finally:
        assert_no_warnings(fprime_test_api)


def test_ping_pong_one_two(fprime_test_api, data_port_one, data_port_two):
    try:
        exchanges = [
            (
                max_size_tc_frame(packet_number),
                max_size_tc_frame(packet_number + PING_PONG_EXCHANGE_COUNT),
            )
            for packet_number in range(PING_PONG_EXCHANGE_COUNT)
        ]
        received = []

        start = time.monotonic()
        for outbound, reply in exchanges:
            data_port_one.write(outbound)
            received.append(data_port_two.read(len(outbound)))

            data_port_two.write(reply)
            received.append(data_port_one.read(len(reply)))
        elapsed = time.monotonic() - start

        assert received == [packet for exchange in exchanges for packet in exchange]
        assert elapsed < PING_PONG_EXCHANGE_MAX_SECONDS, (
            f"Expected {PING_PONG_EXCHANGE_COUNT * 2} max-size packets to "
            f"exchange in less than {PING_PONG_EXCHANGE_MAX_SECONDS:.1f}s, "
            f"took {elapsed:.1f}s"
        )
    finally:
        assert_no_warnings(fprime_test_api)
