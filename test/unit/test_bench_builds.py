"""The bench file's build names pick how an image is built."""

import bench
import pytest

TWO_KINDS = """
[one]
usb_serial = "297879DC695E88EE"
family = "rp2350"
build = "rust-v2"
board = "rust-v2"
probe = "2e8a:000c:E664A836A33A8037"
chip = "RP235x"

[two]
usb_serial = "2037345748455006003B0027"
family = "stm32"
build = "proves_radio_stick_v3"
board = "proves_radio_stick_v3"
probe = "2e8a:000c:E665D0C59B283A31"
chip = "STM32U575VI"
"""


def test_a_rust_prefixed_build_is_the_rust_port():
    sticks = bench.parse(TWO_KINDS)

    assert bench.is_rust_build(sticks["one"])


def test_a_rust_build_of_a_board_that_does_not_exist_is_a_clear_error():
    bad = TWO_KINDS.replace('build = "rust-v2"', 'build = "rust-v9"')

    with pytest.raises(bench.BenchError, match="crates/boards.toml"):
        bench.parse(bad)


def test_an_f_prime_build_is_not_the_rust_port():
    sticks = bench.parse(TWO_KINDS)

    assert not bench.is_rust_build(sticks["two"])


def test_a_rust_only_build_leaves_the_f_prime_image_alone(monkeypatch):
    built = []
    monkeypatch.setattr(
        bench, "_build_rust_image", lambda stick: built.append(stick.build)
    )
    monkeypatch.setattr(
        bench, "_run", lambda *a, **k: pytest.fail("built an F Prime image")
    )

    bench.build_images(bench.parse(TWO_KINDS), rust_only=True)

    assert built == ["rust-v2"]
