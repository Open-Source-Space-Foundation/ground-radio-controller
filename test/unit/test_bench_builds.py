"""The bench file's build names pick the board an image is for."""

import bench
import pytest

TWO_KINDS = """
[one]
usb_serial = "297879DC695E88EE"
family = "rp2350"
build = "proves_radio_stick_v2"
probe = "2e8a:000c:E664A836A33A8037"
chip = "RP235x"

[two]
usb_serial = "2037345748455006003B0027"
family = "stm32"
build = "proves_radio_stick_v3"
probe = "2e8a:000c:E665D0C59B283A31"
chip = "STM32U575VI"
"""


def test_a_build_that_is_no_board_is_a_clear_error():
    bad = TWO_KINDS.replace("proves_radio_stick_v2", "proves_radio_stick_v9")

    with pytest.raises(bench.BenchError, match="crates/boards.toml"):
        bench.parse(bad)


def test_a_bench_file_with_the_old_board_key_still_loads():
    old = TWO_KINDS.replace(
        'build = "proves_radio_stick_v2"',
        'build = "proves_radio_stick_v2"\nboard = "proves_radio_stick_v2"',
    )

    assert bench.parse(old)["one"].build == "proves_radio_stick_v2"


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

    assert (images / "proves_radio_stick_v2" / "firmware.uf2").is_file()
    assert (images / "proves_radio_stick_v3" / "firmware.elf").is_file()
    assert not (images / "proves_radio_stick_v3" / "firmware.uf2").exists()


def test_install_fails_when_a_stick_has_no_image(tmp_path):
    (tmp_path / "dictionary.json").write_text("{}")

    with pytest.raises(bench.BenchError, match="proves_radio_stick_v2-rust.elf"):
        bench.install_images(bench.parse(TWO_KINDS), tmp_path)
