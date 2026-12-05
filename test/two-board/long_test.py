"""These tests require two flashed boards connected to the PC."""

import time

from common import MAX_LORA_DATA_FRAME_SIZE, assert_no_warnings, max_size_tc_frame

LONG_FRAME_COUNT = 64
PING_PONG_EXCHANGE_COUNT = 32
PING_PONG_EXCHANGE_MAX_SECONDS = 60.0


def _stream(frames, write_port, read_port) -> bytes:
    """Send the frames one behind the link: write frame i, then read frame i-1.

    Delivery, not a clock, sets the pace, so the stream runs as fast as the
    link allows and never has more than two frames queued, at any link speed.
    """
    received = b""
    for number, frame in enumerate(frames):
        write_port.write(frame)
        if number > 0:
            received += read_port.read(len(frames[number - 1]))
    return received + read_port.read(len(frames[-1]))


def test_link_one_to_two_64_max_tc_frames(
    fprime_test_api, data_port_one, data_port_two
):
    try:
        frames = [
            max_size_tc_frame(frame_number) for frame_number in range(LONG_FRAME_COUNT)
        ]
        sent = b"".join(frames)
        received = _stream(frames, data_port_one, data_port_two)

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
        received = _stream(frames, data_port_two, data_port_one)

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
