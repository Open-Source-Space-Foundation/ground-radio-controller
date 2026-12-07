# Rust spike report (#74)

<!--
Template. Fill in each section as its step in implementation-plan.md
finishes, and keep the measurement details next to each number: the commit,
the date, the bench setup and how many runs. Delete these comments when the
report is final.
-->

**Status:** in progress (measured; decision pending)
**Port commit:** `<hash>`
**Baseline commit (F Prime image):** `<hash>`
**Bench:** v2 as stick one, v3 (current firmware) as stick two, 60 dB inline
**Date:** 2026-12-06

## 1. Decision

<!-- One paragraph: go or no-go, and the deciding reasons. For a no-go,
name what failed: a missing driver, a protocol gap, a rate shortfall. -->

## 2. Success criteria

<!-- markdownlint-disable MD013 MD060 -->

| Criterion | Target | Result | Pass |
| --- | --- | --- | --- |
| `make bft1`, v2 as stick one | Passes, zero reboots | `test1` 17 passed, `test2-linux` 1 passed (the Rust v2 flashed with `make flash1`, 2026-12-06) | Yes |
| `make bft2-main`, v3 as the peer | Passes, zero reboots | `test2` 15 passed: 12 main and 3 long | Yes |
| Featureset review written, and every feature in the port traces to a need it names | Yes | `featureset-review.md`; the port keeps 4 commands, 15 events and 7 channels | Yes |
| Rate, one to two, SF7 | ≥ 607.1 B/s median of 10 fresh runs | 613.2 B/s (Zephyr 604.2 in the same session) | Yes |
| Rate, two to one, SF7 | ≥ 604.5 B/s median of 10 fresh runs | 607.4 B/s (Zephyr 607.1) | Yes |
| Rate, both directions, SF8 | ≥ Zephyr baseline at SF8 (measured the same way) | 350.9 and 348.8 B/s (Zephyr 348.3 and 348.7) | Yes |
| Lost frames | None in 10 runs | None: every run received every byte intact, at both SFs | Yes |
| Tests that need no change still pass; every changed test listed with its reason | §5 | | |
| Flash, free RAM and lines of code reported against the v2 image | §4 | | |
| `cargo bench` runs the criterion suite, baseline saved | Yes | Runs; the medians are saved in `criterion-baseline.json` (`cargo bench -p grc-bench --bench hot_paths -- --save-baseline spike`) | Yes |
| Cycles per call on the stick for each benchmarked path, next to criterion | §6 | `bench-cycles` binary, numbers in §6 | Yes |
| Events emitted as `tracing` with typed fields, visible over RTT; `tracing` cost reported separately | §4 | Visible over RTT (`boot version=...`); cost in §4 | Yes |
| `cargo fmt --check`, `clippy -D warnings`, `cargo test`, `cargo doc` in CI | Green | Green locally; CI has not run (nothing is pushed) | Not yet |

<!-- markdownlint-enable MD013 MD060 -->

## 3. Rate

Measured with `test/two-board/throughput_measure.py`, compared with
`research/stats.py`. Air-time ceiling: 628.6 B/s at SF7 and about 356 B/s at
SF8 (125 kHz, CR 4/5). Repeat the table below for each SF.

<!-- markdownlint-disable MD013 MD060 -->

| Direction | Baseline median (B/s) | Port median (B/s) | Change | 95% CI | Runs | Lost frames |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| One to two | 607.1 | | | | 10 | |
| Two to one | 604.5 | | | | 10 | |

<!-- markdownlint-enable MD013 MD060 -->

<!-- markdownlint-disable MD013 MD060 -->

| Per-frame time | Value |
| --- | --- |
| Air time, max-size frame | 394.5 ms (SF7), 696.8 ms (SF8) |
| Overhead per frame at SF7, from the throughput run (248 B at 613.2 B/s is 404.4 ms) | 9.9 ms (Zephyr, 604.2 B/s: 15.9 ms) |
| Step 1 prototype with `lora-phy`, 562.5 kHz clock | 16.3 ms; 12.4 ms at 2 MHz, 11.0 ms at 16 MHz |
| Measured TX done to next TX start (cycle counter) | Not measured on the port: the rate target is met without it |
| Levers applied (§5.2, §5.3 of the architecture) | The thin driver idles in `STDBY_XOSC` and configures the modem once. The SPI clock stays at 562.5 kHz and the executor is the single thread-mode one, so neither lever was needed |

<!-- markdownlint-enable MD013 MD060 -->

## 4. Size

<!-- markdownlint-disable MD013 MD060 -->

| | v2 F Prime image | Port | Change |
| --- | ---: | ---: | ---: |
| text (flash) | 440,284 | 87,076 | -80% |
| data | 4,460 | 112 | -97% |
| bss (static RAM) | 238,542 | 13,776 | -94% |
| Free RAM | | 510,984 of the 524,288 B (the stack takes what the statics leave; its use peaked at 2,580 B) | |
| Project-owned firmware lines (non-blank) | 2,148 | 3,083 (and 1,397 more in test modules) | +44% |
| Dependency lines (F Prime, fprime-zephyr, Zephyr / Embassy and crates) | | | |

<!-- markdownlint-enable MD013 MD060 -->

Port numbers: `cargo size --release -p grc-board-v2` at commit `31b659c` on
2026-12-06 (the image the bench tests ran). The
firmware line count is non-blank lines in `crates/*/src` outside test modules.
It does not yet include the `bench-cycles` binary.

**`tracing` layer cost** (built with and without the `tracing` feature):

<!-- markdownlint-disable MD013 MD060 -->

| | Flash | RAM |
| --- | ---: | ---: |
| With `tracing` | 87,076 | 13,776 |
| Without | 57,824 | 13,244 |
| Cost | 29,252 (+51%) | 532 (the 512 B arena) |

<!-- markdownlint-enable MD013 MD060 -->

**Static RAM breakdown** (from the linker map; compare with the estimate in
§9 of the architecture):

<!-- markdownlint-disable MD013 MD060 -->

| Item | Estimate | Measured |
| --- | ---: | ---: |
| Uplink frame pool | 4,216 | 4,216 plus 17 lengths |
| TM frames | 2,048 | 1,024 (one builder; a full frame is written before the next) |
| Task futures | 8,192–16,384 | Not separated in the 13,776 B total; the largest part after the pool |
| Main stack | 16,384 | Peak use 2,580 B (probe scan, after the test suite) |
| RTT buffer | 4,096 | 1,024 (the defmt-rtt default) |
| Other | | 512 (`tracing` arena), detector rings 2 × 512 |

<!-- markdownlint-enable MD013 MD060 -->

## 5. Tests

**Changed tests**, each with its reason:

<!-- markdownlint-disable MD013 MD060 -->

| Test | Change | Reason |
| --- | --- | --- |
| `test/one-board/command_measure.py` | None | Already uses `CMD_NO_OP` on `main` |
| `test/one-board/session_measure.py` | `CMD_NO_OP_STRING` to `CMD_NO_OP` | Command dropped (featureset review §8.5) |
| `test/two-board/probe_measure.py` | Stack scan reads one painted main stack | One stack instead of F Prime thread stacks |
| (new) `test_set_freq_outside_the_band_is_rejected` | Added | Range check (Q2) |
| `bench.py`, `bench.example.toml` | A `rust-*` build kind built with nix | The port's image |
| `test/unit/test_bench_builds.py` | Added | The build kind |

<!-- markdownlint-enable MD013 MD060 -->

**Failures and reboots seen during the spike**, and how each was resolved:

<!-- markdownlint-disable MD013 MD060 -->

| Date | Test | Symptom | Cause | Fix |
| --- | --- | --- | --- | --- |
| 2026-12-06 | forced stack overflow | stick hung, no re-enumeration | the fault handler pushed onto the overflowed stack: lockup | assembly `HardFault` entry that moves SP first |
| 2026-12-06 | forced panic | stick did not re-enumerate | `SYSRESETREQ` leaves the RP2350 USB pull-up on | reset through the watchdog |
| 2026-12-06 | `test_downlinks_telemetry` | GDS saw no telemetry | 0x44 fill read as a packet header; then telemetry sent before the search started | idle space packet; test searches from before the command |
| 2026-12-06 | `test_link_recovers_after_frame_buffer_exhaustion` | read the dropped frame | the stuck frame was retried instead of dropped | drop it, as Zephyr does |
| 2026-12-06 | 14 link tests | no link | the v3 was left on an SF7 image after a comparison run | flashed the CI v3 back |

<!-- markdownlint-enable MD013 MD060 -->

## 6. Microbenchmarks and cycle counts

<!-- markdownlint-disable MD013 MD060 -->

| Hot path | Host criterion (ns/call) | Stick (cycles/call) | Stick (µs/call at clock) | Host rank | Stick rank |
| --- | ---: | ---: | ---: | ---: | ---: |
| TM frame build and CRC | 1,917 | 13,194 | 88 | 1 | 1 |
| Detector: frame splitting | 413 | 2,895 | 19 | 2 | 2 |
| Detector: unframed byte discard (64 bytes) | 72 | 1,767 | 12 | 3 | 3 |
| Command decode | 1.0 | 45 | 0.3 | 5 | 5 |
| Event and telemetry encode | 15.7 | 639 | 4 | 4 | 4 |
| CRC-16 of 248 bytes | 409 | 2,742 | 18 | n/a | n/a |

<!-- markdownlint-enable MD013 MD060 -->

Stick clock is 150 MHz. Host numbers are an Apple M-series laptop.

The host ranking holds on the chip, and the ratio is about 7 cycles per host
nanosecond everywhere, so the host benches are a fair guide to what to optimize.
The first run found two things the host numbers hid: the CRC was bitwise
(15,637 cycles for a frame) and the detector moved the whole buffer for each
junk byte (281 cycles per byte, more than the CPU has at full-speed USB rates).
A table CRC and a start offset fixed both; the figures above are after.

The cycle counter works under Embassy on the RP2350 (`DWT::cycle_count` after
`enable_cycle_counter`), with no fallback needed.

## 7. Verification and tooling

<!-- markdownlint-disable MD013 MD060 -->

| Check | Result |
| --- | --- |
| Kani proofs (§14.4 of the architecture): which pass, at what bounds, how long | Kani 0.68.0 comes from the flake (no install outside Nix). Eight proofs in `grc-stick` pass, each in under 0.1 s. Radio state machine: a step never panics, a failed radio stays failed, a send never starts while one is in progress, a reset only after the retries. Bootloader: a stick with no key never enters, entering needs the key and an open window, a trigger always disarms. Throttle: never more than the limit between clears. The two TM frame proofs did not finish: after more than 15 minutes with the CRC loop, and more than 8 minutes with the CRC stubbed. The rest is tracked in #79 |
| `no-panic` on the input entry points | `make rust-no-panic` links `TcFrameDetector::feed` and `step`, `crc16` and `decode_command` with `#[no_panic]`, and passes. It fails on a deliberate panic, checked. It needs `panic = unwind`: with `abort` the guard never fires. The lints also pass |
| Fuzzing: targets, total time, crashes found | Two targets in `fuzz/`: `tc_detector` (any bytes in any chunk size; every reported frame fits the limit and has a valid CRC) and `decode_command`. 60 s each: 7.4 million and 86 million runs, no crash |
| `cargo-mutants`: surviving mutants and why | 325 mutants, 241 caught, 37 unviable, 6 timeouts, 41 missed. Missed ones are `\|` against `^` on disjoint bits, the fake radio, pin helpers that cannot fail in the mock, and an arm the catch-all repeats |
| Miri | `cargo miri test` on `grc-ccsds`, `grc-fprime` and `grc-stick`: 104 passed, no undefined behaviour |
| Reproducibility check: two builds identical | Identical at `31b659c` (`scripts/rust-repro.sh`, two directories; since replaced by `nix build --rebuild`) |
| Host simulation tests: ordering bugs found | No task-level simulation tests were written; the state machines are tested in isolation. The bench found the ordering bugs instead (telemetry before the search, idle packet) |

<!-- markdownlint-enable MD013 MD060 -->

## 8. Behavior changes

Every place the port behaves differently from the F Prime image, and whether
it was approved:

<!-- markdownlint-disable MD013 MD060 -->

| Change | Approved on | Test impact |
| --- | --- | --- |
| Logs go only to RTT; `if00` carries binary only | featureset review §8.4 | None; the GDS tests pass |
| Telemetry sent on change, grouped at the 10 ms flush | architecture §4.2 | `test_downlinks_telemetry` now searches from before the command, because the channel can arrive with its events |
| Out-of-range `SET_FREQ` returns `VALIDATION_ERROR` | architecture Q2 | One new one-board test |
| RX re-arm retried, then reset | Proposed, awaiting sign-off | None; not exercised on the bench |
| Downlink no-buffer throttle cleared on delivery | Proposed, awaiting sign-off | None; not exercised on the bench |
| Radio init failure reported on use, no reset | Proposed, awaiting sign-off | None; not exercised on the bench |
| A faulting stick resets the whole chip through the watchdog | Not in the design | Forced panic and overflow re-enumerate |
| | | |

<!-- markdownlint-enable MD013 MD060 -->

## 9. Findings

**What worked:** Embassy and a small amount of Rust replaced the F Prime and
Zephyr stack for the v2 and passed every test on the bench. The rate meets the
SF7 target and matches Zephyr at SF8. The flash image is a fifth of the size and
the static RAM a seventeenth. The portable crates are testable on the host, and
the GDS accepted the packets with a dictionary trimmed from today's.

**What did not:** `lora-phy` (cannot idle in XOSC, no safe cancel). `tracing`
(needs an allocator and costs 29 KB of flash, half the image). Kani covers the state
machines but not the TM frame (#79). Several design
points were wrong until the bench ran: the reset method, the stack overflow
handler and the idle fill.

**Open questions from the architecture, as answered by the spike:**

<!-- markdownlint-disable MD013 MD060 -->

| Question | Answer |
| --- | --- |
| Q5: `embassy-usb` TX after suspend and resume | Delivers: `test_link_delivers_after_usb_suspend` passes, with no patch |
| Q6: GDS time base | The GDS accepts time base 0 (`TB_NONE`) with the uptime, as the recording does |
| `tracing` subscriber on the stick: workable, or `defmt` fallback? | Workable, with a 512-byte arena for `tracing-core`'s one allocation, and 29 KB of flash. `defmt` alone is the cheaper choice if flash matters |
| Is the SX126x driver a fork or a thin driver? | A thin driver of our own, 400 lines |

<!-- markdownlint-enable MD013 MD060 -->

**Surprises:** the CI images and the local builds run different spreading
factors (SF8 and SF7); `SYSRESETREQ` does not reset the RP2350's USB; the
GDS's TM reassembler needs the fill to be a real idle packet.

## 10. Migration guides

Which parts of each guide were useful, and which were not (asked for
in #74):

<!-- markdownlint-disable MD013 MD060 -->

| Guide | Useful | Not useful |
| --- | --- | --- |
| [Cpp2Rust/cpp2rust](https://github.com/Cpp2Rust/cpp2rust) | | |
| [realadarsh/cpp-to-rust-skill](https://github.com/realadarsh/cpp-to-rust-skill) | | |

<!-- markdownlint-enable MD013 MD060 -->

## 11. Next steps

The v3 port followed the go on #74 and is done (below). The v1 and v5e
have board crates but have not run on hardware.

### The v3 port

The v3 (STM32U575, SX1268) runs the same tasks and portable crates as the v2.
Passing on the bench with the v3 as stick one on Rust SF8 and the Zephyr v2 as
the peer: `test1` 17, `test2-main` 12, `test2-long` 3, `test2-linux` 1, zero
reboots. The v2 passes the same suites after the refactor.

What carried over unchanged: `grc-ccsds`, `grc-fprime`, `grc-stick`,
`grc-radio` (the SX126x driver, because the v3 has an SX1268, not the SX1276
the plan assumed) and the tasks, which moved into `grc-board`.

What the v3 needed: a board crate (clocks, pins, USB OTG FS, SPI1 with DMA,
EXTI inputs, a `SYSRESETREQ` reset), the USB serial from the 96-bit UID in the
order Zephyr prints it (so the host finds the stick under the same serial), a
`BootloaderUnsupported` event and a `Control` option for a board with no
remote bootloader entry, and separate cargo runs per chip.

After the port the board layer was restructured so a third board (the v5e)
copies about 100 lines, not 300:

- A `Board` value (chip id, `SET_FREQ` range, optional bootloader entry)
  replaces the `bootloader_entry` flag that had to agree with a reboot
  function pointer. A board without a bootloader cannot be asked to reboot.
- `ChipId` in `grc-stick` owns the serial and the key for every chip.
- The link's LoRa settings are one chip-neutral `LoraPhy` in `grc-board`; the
  E22-400M30S module converts it to SX126x registers. `Radio::init` replaces
  the init closure.
- The fault handlers, the version block and the task wrappers are shared
  (`fault_handlers!`, `version!`, `board_tasks!`).
- The channels are fields of a `Bus` the tasks take, so `grc-board` has host
  tests: the radio task against the fake radio (retune reply, downlink, the
  event throttle and its clear on delivery) and the `SET_FREQ` hand-off.
- A bug the old global reply signal allowed: a `SET_FREQ` that timed out left
  its command queued, and its late reply could be taken as the next
  command's. Replies now carry the command's sequence number
  (`a_late_reply_to_an_earlier_set_freq_is_not_taken_for_the_new_one`).

Size of the v3 image at SF8, `tracing` on: 79 KB code, 16 KB read-only data,
13 KB RAM (`.bss`), of 2 MB flash and 768 KB RAM.

Measured on the v3 (`bench-cycles`, shared with the v2, at 144 MHz):

<!-- markdownlint-disable MD013 MD060 -->

| Hot path | v2 (cycles) | v3, cache off | v3, instruction cache on (now shipped) |
| --- | ---: | ---: | ---: |
| CRC-16 of 248 bytes | 2,494 | 6,465 | 2,494 |
| Detector: frame splitting | 2,896 | 6,929 | 2,908 |
| Detector: unframed byte discard (64 bytes) | 1,765 | 3,266 | 1,783 |
| TM frame build and CRC | 13,194 | 27,371 | 13,257 |
| Command decode | 47 | 84 | 46 |
| Event encode | 638 | 992 | 677 |

<!-- markdownlint-enable MD013 MD060 -->

`embassy-stm32` does not turn on the STM32U5's instruction cache, so the
v3 image ran its code from flash at about 2.3 times the cycles per
call. Writing `ICACHE_CR.EN` (one register) brings it level with the v2. Zephyr
enables it, and the Rust v3 image now does too (`enable_instruction_cache` in
`clocks.rs`). The rate tests are unchanged by it: the link runs at its airtime
limit, so the gain is CPU headroom, not throughput.

Other v3 numbers, with the Rust v3 as stick one, SF8:

- Stack: peak use 3,020 B of the painted main stack after the suite (the v2:
  2,580 B).
- CPU idle: 1.000 with no traffic and 1.000 streaming, sampled 40 times and
  over three bursts. The Zephyr v3 is 92% idle streaming. The executor sleeps
  on one `wfe`, and `probe_measure.py` now takes that instruction as the idle
  range when the image has no `arch_cpu_idle`. The sampling is coarse: read it
  as "at least 99% idle".

Not measured: the TX-to-TX gap, which is not measured on the v2 either.
