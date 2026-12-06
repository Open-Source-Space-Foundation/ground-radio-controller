# Rust spike implementation plan

The order of work for #74, following the featureset review
(`featureset-review.md`) and the architecture (`architecture.md`). Steps go
in order of risk: the things most likely to end the spike come first. Each
step has exit criteria. A step is done when its criteria hold on the bench,
not when its code is written.

Section numbers (§) refer to `architecture.md`.

## Ordering constraint from the tests

Most HIL tests take the `fprime_test_api` fixture, including the data-link
tests in `test/two-board/main_test.py`. Its setup waits for `CMD_NO_OP` to
return `OpCodeCompleted` (`test/conftest.py`, `_booted`). So the control
port must answer `CMD_NO_OP` before almost any test can run against the
port. Only three tests use the data ports alone:
`test_link_one_to_two_back_to_back_packets`,
`test_link_delivers_burst_that_fills_uplink_buffers` and
`test_link_recovers_after_frame_buffer_exhaustion`. That is why the control
port core (step 4) comes before the relay (step 5).

## Step 0. Before any code

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| Merge the metric baselines (`perf/metric-baselines`) | Baselines on `main`; `make bft1-main` and `make bft2-main` pass on `main` (the #74 prerequisite) |
| Check the v5e's MCU and radio wiring for Embassy support | Written finding. If unsupported, decide whether the spike still makes sense before going on |
| Sign off on the featureset review and the architecture, including the proposed behavior changes (RX re-arm retry, downlink throttle clear, radio init failure handling) | Approved on #74 |
| Answer Q1 (dictionary source), Q4 (frame pool vs USB backpressure), Q12–Q15 (tooling) | Answers recorded in `architecture.md` |
| Check the facts the design rests on: the SX126x sync word Zephyr writes; the E22-400M30S band; embassy-rp's unique ID matches the Zephyr HWINFO serial string; `lora-phy` support for DIO3 TCXO, rx-boosted, the BUSY wake-up delay and `STDBY_XOSC` idle; the fastest SPI clock the v2 wiring allows; the GDS time base in `tm-from-stick.bin` (Q6); whether `headroom_measure` needs telemetry every second (Q7) | Each recorded in `architecture.md` with its source |
| Write `GLOSSARY.md` and the ADRs in `docs/adr/` (Rust and Embassy; Cargo and Nix; logs to RTT only; telemetry on change; commit-hash version and reproducible builds; `SET_FREQ` range check) | Files merged |

<!-- markdownlint-enable MD013 MD060 -->

## Step 1. Prototypes (throwaway)

Two prototypes on the v2 that answer the riskiest questions before the real
code is written. They live on a branch and are not merged.

<!-- markdownlint-disable MD013 MD060 -->

| Prototype | What it proves | Exit criterion |
| --- | --- | --- |
| P1: two CDC ACM ports on `embassy-usb` | The descriptors, the `if00`/`if02` naming and the serial string match today's, and TX queued during a USB suspend goes out on resume (Q5) | `bench.wait_for_ports` finds both ports by serial; a manual suspend and resume delivers queued bytes |
| P2: bare SX126x send loop | One max-size frame (252 B) every send, with the gap from TX done to the next TX start measured with the cycle counter | Gap ≤ 14 ms (§5.2), and frames heard by the v3 |

<!-- markdownlint-enable MD013 MD060 -->

**Checkpoint.** If P2 cannot meet the budget, or P1 cannot resume after
suspend, stop and decide before going on: those are the no-go findings the
issue asks for.

## Step 2. Workspace and tooling

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| Cargo workspace at the repo root, the five crates (§2), `rust-toolchain.toml`, `[workspace.dependencies]`, `[workspace.lints]` (§14.2), documented MSRV | `cargo check` on the host and for `thumbv8m.main-none-eabihf` |
| Flake: toolchain from `rust-toolchain.toml`, `crane` build, the cargo tools (§14), `nix flake check` | `nix flake check` passes on empty crates |
| CI: the per-PR and nightly jobs (§14.7), including the reproducibility check (§10) | CI green; two builds in different directories are identical |
| `CHANGELOG.md`, `CONTRIBUTING.md`, per-crate READMEs | Present; `cargo doc` clean with `-Dwarnings` |
| `cargo fmt` and `taplo` hooks in pre-commit | `make fmt` formats Rust and TOML |

<!-- markdownlint-enable MD013 MD060 -->

## Step 3. Board bring-up and bench integration

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| `grc-board-v2` boots, logs `version=<hash>` over RTT, keeps the version in a static in flash (§10) | `make attach1` shows the version line |
| `tracing` subscriber over `defmt-rtt` (§12) | A test event with typed fields appears in `make attach1` |
| Panic handler: RTT log, then reset (§6.3) | A forced panic re-enumerates the stick |
| `MSPLIM` and `flip-link` (§14.3) | A forced stack overflow faults and resets |
| Both CDC ACM ports from P1, made production code | Ports found by serial |
| `bench.py`: the `rust-v2` build kind builds with `nix build` and copies to today's file names (§11) | `make flash1` flashes the Rust image; `make gdb1` stops at `main` |

<!-- markdownlint-enable MD013 MD060 -->

## Step 4. Control port core

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| The dictionary subset, generated per Q1, plus the test that its IDs and names equal today's (§13) | Test passes |
| `grc-ccsds`: CRC-16, TC frame parse, space packets, TM frame build | Unit and property tests; Kani proofs for the TM frame (§14.4) |
| `grc-fprime`: command decode, event and telemetry encode | The 7 recorded commands in `tc-from-gds.bin` decode |
| Control uplink, dispatcher, `CMD_NO_OP`, the command events (§4.3) | Host tests |
| TM downlink with the 10 ms flush (§4.2), `usb_ctrl_tx` | `research/gds_session_check.py` accepts frames the port builds |
| Telemetry on change: `CommandsDispatched` | Host test |
| On the bench | The conftest boot check passes; `test_command_round_trip_is_fast` and `test_downlinks_telemetry` pass |

<!-- markdownlint-enable MD013 MD060 -->

## Step 5. Data relay

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| TC frame detector (§3.1) | Unit and property tests; Kani proof (§14.4); `no-panic` on `push` (§14.3); fuzz target |
| Frame pool, uplink channel, `NoBufferAvailable`, `FrameDetectionSizeError` | Host tests |
| `grc-radio`: the `Radio` trait, SX126x adapter, host fake | Host tests against the fake |
| Radio task state machine (§6.1), event throttling (§4.4) | Host simulation tests with mock time; Kani proof of the step function |
| Startup sequence (§7) | Stick enumerates with the radio unplugged from power; `CMD_NO_OP` still answers |
| Downlink: header strip, < 4 B rejection, depth-2 channel, `usb_data_tx` | Host tests |
| Telemetry: `BytesSent`, `BytesReceived`, `LastRssi`, `LastSnr`, `SendFailures`, uplink queue depth | Host tests |
| On the bench, v3 (current firmware) as the peer | Every data-link test in `test/two-board/main_test.py` except the frequency tests, and the data-port tests in `test/one-board/main_test.py`, pass with zero reboots |

<!-- markdownlint-enable MD013 MD060 -->

## Step 6. Frequency change

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| `SET_FREQ` with the range check (Q2), the radio command channel and the 2 s reply ceiling (§4.3) | Host tests |
| The new one-board test for an out-of-range `SET_FREQ` (§13) | Passes |
| On the bench | `test_link_survives_valid_freq_change` and `test_link_breaks_after_mismatched_freq` pass |

<!-- markdownlint-enable MD013 MD060 -->

## Step 7. Bootloader

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| `Board::chip_id`, the key derivation, the bootloader state machine (§6.2) | Host tests; Kani proof (§14.4) |
| Reset ordering through `usb_ctrl_tx` (§6.3) | Host simulation test: the event is written before the reset, and the 500 ms ceiling holds with an unread port |
| On the bench | The `test_bootloader_*` and `test_enter_bootloader_*` tests pass; `scripts/remote-flash.sh` reflashes the stick |

<!-- markdownlint-enable MD013 MD060 -->

## Step 8. Full suite and rate

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| `make bft1` on the v2 as stick one | Passes, zero reboots |
| `make bft2-main` with the v3 as the peer | Passes, zero reboots |
| `test/two-board/long_test.py` | Passes |
| `throughput_measure.py`, 10 fresh runs, 60 dB inline, once at SF7 and once at SF8 | At SF7: median ≥ 607.1 B/s one to two and ≥ 604.5 B/s two to one. At SF8: not worse than the Zephyr baseline measured the same way (Step 0 gap); no lost frames in 10 runs. Compare with `research/stats.py` |
| If the rate falls short | Apply the levers in §5.2 (SPI clock, configure only on change), then §5.3 (interrupt executor), measuring each |

<!-- markdownlint-enable MD013 MD060 -->

## Step 9. Measurements

<!-- markdownlint-disable MD013 MD060 -->

| Task | Exit criterion |
| --- | --- |
| Test changes from §13: `command_measure.py` to `CMD_NO_OP`, the `probe_measure.py` stack scan, `test/README.md` | Merged; each listed in the report |
| `criterion` benches for the hot paths, baseline saved; `research/program.md` updated so a track can use one as its metric | `cargo bench` runs; `research/stats.py` reads the estimates |
| `bench-cycles` binary (§12), cycles per call for each benchmarked path | Results next to the criterion numbers |
| Flash, RAM and line counts against the §7 baseline in the featureset review; `tracing` cost with and without the feature | Numbers in the report |
| `cargo-mutants` on the detector and the state machines | Surviving mutants fixed or explained |

<!-- markdownlint-enable MD013 MD060 -->

## Step 10. Spike report and decision

Fill in `spike-report.md` (the template next to this plan) and post it
on #74. Then make the go or no-go call the issue describes: go means port
the v3 next; no-go means write down what failed and close the spike.

## Tracking

Each step is a sub-issue of #74, opened when the step before it starts. Fill
in the spike report as each step finishes, not at the end. The numbers are
easier to trust when they are recorded the day they are measured.
