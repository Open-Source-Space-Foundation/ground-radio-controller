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


def test_install_puts_each_sticks_release_files_where_flashing_looks(
    monkeypatch, tmp_path
):
    source, images = tmp_path / "source", tmp_path / "images"
    source.mkdir()
    for name in ("proves_radio_stick_v2-rust.elf", "proves_radio_stick_v2-rust.uf2"):
        (source / name).write_text(name)
    (source / "proves_radio_stick_v3-rust.elf").write_text("v3")
    (source / "dictionary.json").write_text("{}")
    monkeypatch.setattr(bench, "IMAGES", images)

    bench.install_images(bench.parse(TWO_KINDS), source)

    assert (images / "build-artifacts-rust-v2" / "zephyr.uf2").is_file()
    assert (images / "build-artifacts-proves_radio_stick_v3" / "zephyr.elf").is_file()
    assert not (
        images / "build-artifacts-proves_radio_stick_v3" / "zephyr.uf2"
    ).exists()


def test_install_fails_when_a_stick_has_no_image(tmp_path):
    (tmp_path / "dictionary.json").write_text("{}")

    with pytest.raises(bench.BenchError, match="proves_radio_stick_v2-rust.elf"):
        bench.install_images(bench.parse(TWO_KINDS), tmp_path)
