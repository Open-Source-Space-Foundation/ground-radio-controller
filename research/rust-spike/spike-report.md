# Rust spike report (#74)

<!--
Template. Fill in each section as its step in implementation-plan.md
finishes, and keep the measurement details next to each number: the commit,
the date, the bench setup and how many runs. Delete these comments when the
report is final.
-->

**Status:** in progress / go / no-go
**Port commit:** `<hash>`
**Baseline commit (F Prime image):** `<hash>`
**Bench:** v2 as stick one, v3 (current firmware) as stick two, 60 dB inline
**Date:** YYYY-MM-DD

## 1. Decision

<!-- One paragraph: go or no-go, and the deciding reasons. For a no-go,
name what failed: a missing driver, a protocol gap, a rate shortfall. -->

## 2. Success criteria

<!-- markdownlint-disable MD013 MD060 -->

| Criterion | Target | Result | Pass |
| --- | --- | --- | --- |
| `make bft1`, v2 as stick one | Passes, zero reboots | | |
| `make bft2-main`, v3 as the peer | Passes, zero reboots | | |
| Featureset review written, and every feature in the port traces to a need it names | Yes | | |
| Rate, one to two, SF7 | ≥ 607.1 B/s median of 10 fresh runs | | |
| Rate, two to one, SF7 | ≥ 604.5 B/s median of 10 fresh runs | | |
| Rate, both directions, SF8 | ≥ Zephyr baseline at SF8 (not yet measured) | | |
| Lost frames | None in 10 runs | | |
| Tests that need no change still pass; every changed test listed with its reason | §5 | | |
| Flash, free RAM and lines of code reported against the v2 image | §4 | | |
| `cargo bench` runs the criterion suite, baseline saved | Yes | | |
| Cycles per call on the stick for each benchmarked path, next to criterion | §6 | | |
| Events emitted as `tracing` with typed fields, visible over RTT; `tracing` cost reported separately | §4 | | |
| `cargo fmt --check`, `clippy -D warnings`, `cargo test`, `cargo doc` in CI | Green | | |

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
| Measured TX done to next TX start (cycle counter) | |
| Of which: SPI load | |
| Of which: modem configuration | |
| Of which: scheduling | |
| Levers applied (§5.2, §5.3 of the architecture) and their effect | |

<!-- markdownlint-enable MD013 MD060 -->

## 4. Size

<!-- markdownlint-disable MD013 MD060 -->

| | v2 F Prime image | Port | Change |
| --- | ---: | ---: | ---: |
| text (flash) | 440,284 | 86,480 | -80% |
| data | 4,460 | 112 | -97% |
| bss (static RAM) | 238,542 | 13,776 | -94% |
| Free RAM | | | |
| Project-owned firmware lines (non-blank) | 2,148 | 3,083 (and 1,397 more in test modules) | +44% |
| Dependency lines (F Prime, fprime-zephyr, Zephyr / Embassy and crates) | | | |

<!-- markdownlint-enable MD013 MD060 -->

Port numbers: `cargo size --release -p grc-board-v2` at commit `689fd4e` on
2026-12-05 (host build with the stack painting on, before any bench run). The
firmware line count is non-blank lines in `crates/*/src` outside test modules.
It does not yet include the `bench-cycles` binary.

**`tracing` layer cost** (built with and without the `tracing` feature):

<!-- markdownlint-disable MD013 MD060 -->

| | Flash | RAM |
| --- | ---: | ---: |
| With `tracing` | | |
| Without | | |
| Cost | | |

<!-- markdownlint-enable MD013 MD060 -->

**Static RAM breakdown** (from the linker map; compare with the estimate in
§9 of the architecture):

<!-- markdownlint-disable MD013 MD060 -->

| Item | Estimate | Measured |
| --- | ---: | ---: |
| Uplink frame pool | 4,216 | |
| TM frames | 2,048 | |
| Task futures | 8,192–16,384 | |
| Main stack | 16,384 | |
| RTT buffer | 4,096 | |
| Other | | |

<!-- markdownlint-enable MD013 MD060 -->

## 5. Tests

**Changed tests**, each with its reason:

<!-- markdownlint-disable MD013 MD060 -->

| Test | Change | Reason |
| --- | --- | --- |
| `test/one-board/command_measure.py` | `CMD_NO_OP_STRING` to `CMD_NO_OP` | Command dropped (featureset review §8.5) |
| `test/two-board/probe_measure.py` | Stack scan reads one painted main stack | One stack instead of F Prime thread stacks |
| (new) out-of-range `SET_FREQ` | Added | Range check (Q2) |
| | | |

<!-- markdownlint-enable MD013 MD060 -->

**Failures and reboots seen during the spike**, and how each was resolved:

<!-- markdownlint-disable MD013 MD060 -->

| Date | Test | Symptom | Cause | Fix |
| --- | --- | --- | --- | --- |
| | | | | |

<!-- markdownlint-enable MD013 MD060 -->

## 6. Microbenchmarks and cycle counts

<!-- markdownlint-disable MD013 MD060 -->

| Hot path | Host criterion (ns/call) | Stick (cycles/call) | Stick (µs/call at clock) | Host rank | Stick rank |
| --- | ---: | ---: | ---: | ---: | ---: |
| TM frame build and CRC | | | | | |
| Detector: frame splitting | | | | | |
| Detector: unframed byte discard | | | | | |
| Command decode | | | | | |
| Event and telemetry encode | | | | | |

<!-- markdownlint-enable MD013 MD060 -->

Does the host ranking hold on the chip?

Cycle counter usable under Embassy on the RP2350? (If not: the GPIO toggle
fallback and its results.)

## 7. Verification and tooling

<!-- markdownlint-disable MD013 MD060 -->

| Check | Result |
| --- | --- |
| Kani proofs (§14.4 of the architecture): which pass, at what bounds, how long | |
| `no-panic` on the input entry points | |
| Fuzzing: targets, total time, crashes found | |
| `cargo-mutants`: surviving mutants and why | |
| Miri | |
| Reproducibility check: two builds identical | |
| Host simulation tests: ordering bugs found | |

<!-- markdownlint-enable MD013 MD060 -->

## 8. Behavior changes

Every place the port behaves differently from the F Prime image, and whether
it was approved:

<!-- markdownlint-disable MD013 MD060 -->

| Change | Approved on | Test impact |
| --- | --- | --- |
| Logs go only to RTT; `if00` carries binary only | featureset review §8.4 | |
| Telemetry sent on change, not every second | architecture §4.2 | |
| Out-of-range `SET_FREQ` returns `VALIDATION_ERROR` | architecture Q2 | |
| RX re-arm retried, then reset | | |
| Downlink no-buffer throttle cleared on delivery | | |
| Radio init failure reported on use, no reset | | |
| | | |

<!-- markdownlint-enable MD013 MD060 -->

## 9. Findings

**What worked:**

**What did not:**

**Open questions from the architecture, as answered by the spike:**

<!-- markdownlint-disable MD013 MD060 -->

| Question | Answer |
| --- | --- |
| Q5: `embassy-usb` TX after suspend and resume | |
| Q6: GDS time base | |
| `tracing` subscriber on the stick: workable, or `defmt` fallback? | |
| | |

<!-- markdownlint-enable MD013 MD060 -->

**Surprises:**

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

<!-- Go: the v3 port, and what carries over. No-go: what to keep from the
spike, if anything. -->
