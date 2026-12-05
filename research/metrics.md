# Metric catalog

How each candidate metric from #73 is tracked, what it costs to add, and its
baseline on `main` at `b7dba1e700ae` (CI images, SF8, 10 runs, see
`research/bench/baseline-main.json` and iterations `011` and `000-command`).
`research/summary.py` gives the median and IQR of any set of runs;
`research/stats.py` decides KEEP or REVERT.

A measure script is a `*_measure.py` file that pytest does not collect. It
prints `METRIC <name> <value>` lines. Run one with:

```bash
make test2 PYTEST_TESTS=test/two-board/<file>.py PT_ARGS="-s -q"   # test1 for one-board
```

**Compare numbers only at the same spreading factor.** The firmware default
is SF8. The SF7 figures in `BEST.json` came from a local edit of
`lib/fprime-zephyr`; building `main` with only that edit reproduces them
(606.8 / 604.3 B/s, 0.422 s a frame), so the dashboard keeps an SF7 and an SF8
track. SF8's air-time ceiling is 355.9 B/s; SF7's is 628.6 B/s.

**Either stick can be stick one.** `NEAR=proves_radio_stick_v2` makes the v2 stick
one; results carry an `_nv2` suffix in `results.csv`. `make test1` and
`make test2-main` pass that way (14 and 12 tests).

<!-- markdownlint-disable MD013 MD060 -->

Every value is the median of 10 runs on a fresh reset; ± is the IQR half-width.
"Derived" means computed from a measured metric. "Unmeasurable" says what is
missing; it is not a failed attempt.

| Metric | Status | Script and method | Baseline |
|---|---|---|---|
| Sustained throughput | measured | `two-board/throughput_measure.py` | 348.9 / 348.3 B/s (±0.1) |
| Frame delivery ratio under load | measured | `two-board/link_measure.py`: back-to-back bursts of 4, 8, 16 | 1.000 for each |
| Per-frame latency | measured | `link_measure.py`: one frame at a time, write to last byte | 0.7285 s (±0.003) |
| Radio gap between frames | derived | frame period (248 B / throughput = 0.7108 s) less SF8 airtime (0.6968 s, Semtech formula, 252 B packet, CR 4/5, CRC on) | 14.0 ms a frame, 2.0% of the period |
| Radio turnaround RX to TX (direct) | unmeasurable | needs timestamps in the firmware or a logic analyser on DIO1/BUSY; the derived gap above bounds it | n/a |
| RSSI and SNR | measured | `two-board/headroom_measure.py`: `uhf.LastRssi`, `uhf.LastSnr` on stick one after frames from stick two | -13 dBm, 15 dB (±0) |
| CRC or header errors per 1000 frames | unmeasurable | the radio driver keeps no count and the chip's error counters sit behind SPI; needs a firmware counter. Delivery loss (0 of 16) is the only proxy | n/a |
| Control-port telemetry rate and drop | measured | `headroom_measure.py`: updates per second while commands run; `CommandsDispatched` against the 50 commands sent | 14 updates/s (±0.06); 0 lost; 0 events dropped |
| USB re-enumeration per hour | measured | the suite fails on any re-enumeration; the soak counts failures | 0 in 48.7 min (0 an hour) |
| Resume time after USB suspend | measured | `two-board-linux/resume_measure.py`: wake to kernel active, then to a fresh frame | 0.061 s (±0.001) to active; 0.735 s (±0.007) to a frame |
| Backpressure: unread port, stall and recovery | measured | `two-board/fault_measure.py`: 10 frames unread (past the 2 KiB ring), then a fresh frame | 0.7335 s (±0.007) |
| Mean time to recover per fault | measured | `fault_measure.py`: fresh frame after each fault, compare with the 0.7285 s latency | buffer exhaustion 0.7425 s; unframed bytes 0.772 s; unread port 0.7335 s; USB suspend 0.735 s. Failed radio send: unmeasurable (needs an injection hook) |
| Frames lost at a frequency change | measured | `fault_measure.py`: 8-frame burst while stick one retunes by 25 kHz | 0 |
| Radio active versus idle time | derived | TX duty while streaming is airtime over period | 98.0% transmitting; idle power is unmeasurable (no current probe on the bench) |
| Worst-case interrupt or poll latency | unmeasurable | needs a GPIO toggle in the ISR and a logic analyser. The 100 Hz rate group's `RgMaxTime` is the proxy: 2000 us, the channel's resolution, with 0 cycle slips | n/a |
| Stack high-water marks | measured | `two-board/probe_measure.py`: `CONFIG_INIT_STACKS` fills stacks with 0xAA; the shortest untouched run of at least 2 KiB at the base of a thread stack, read over the probe. Both chips | stick one: v3 4604 B, v2 4576 B used of an 8192 B stack; the far stick (no GDS): 5664 B on both |
| Peak buffer use | measured | `headroom_measure.py`: uplink queue depth peak, `commsBufferManager.HiBuffs`, `NoBuffs` after a 16-frame burst. The data buffer managers report no telemetry | queue 15 of 17; comms buffers 2; 0 with no buffer |
| CPU idle fraction | measured | `probe_measure.py`: DWT PC samples, share inside `arch_cpu_idle`. STM32 only | v3 as stick one: 0.950 idle (±0.03), 0.923 streaming (±0.012); v3 as the far stick 0.9625 / 0.926 |
| CPU idle, RP2350 stick | unmeasurable | PCSR reads 0xFFFFFFFF whether the core sleeps or not, and the probe is intermittently unreachable | n/a |
| Boot to ready | measured | `one-board/command_measure.py`: probe reset to USB enumerated, and to an answered NO_OP | 0.400 s enumerated; 1.018 s (±0.25) ready |
| On-target cycles per call of a hot path | unmeasurable | see "Cycle counts" below | n/a |
| Watchdog resets per hour | unmeasurable | no watchdog is configured (`prj.conf`, board files); the reboot count in the soak is the only proxy | n/a |
| Behavior under injected radio errors | unmeasurable | needs a test-only hook that fails a send or a BUSY wait; no runtime command does | n/a |
| Soak: reboots, lost frames | measured | `make test2-main test2-long test2-linux` on repeat | 13 rounds in 48.7 min: 0 failed tests, 0 re-enumerations, 0 lost frames |
| Free-RAM drift over a soak | unmeasurable | no heap or free-memory channel exists, and stack headroom (above) is the only RAM figure; needs a heap-stats channel | n/a |
| Bench health | measured | `make recover` calls and retried runs, per run | 0 in 130 measurement runs and the soak |

<!-- markdownlint-enable MD013 MD060 -->

## Findings the baseline turned up

- **Main runs SF8.** `lib/fprime-zephyr` upstream defaults `DATA_RATE` to
  `SF_8`; no tracked patch changes it. Iterations `000` to `010` ran SF7 through
  a local edit. Whether main should ship SF7 is a link-budget decision: ask
  first.
- **Telemetry is coalesced.** Channels go out in about one packet a second, so 50
  commands give about 7 `CommandsDispatched` updates. A drop is a final value
  short of the commands sent, not a missing update.
- `SET_FREQ`, `DATA_RATE_PRM_SET` and friends are runtime commands, but stick
  one reloads its defaults on every reset, so a runtime change only lasts inside
  one test.
- Delivery under a burst of 16 loses nothing: the uplink holds 17 buffers.
  A burst past that is the buffer-exhaustion test's job, not a baseline.

## Running a baseline

Download the CI images for the commit (`gh run download <run> -p
'build-artifacts-proves_radio_stick_v*'`), put them in `hil-images/`, then
`make flash2`, `make test1-main test2-main`, and run each measure script ten
times, recovering and retrying a run that hits a bench fault. Keep one
output file per script and feed them to `research/summary.py`.

## Probe-based metrics

`probe_measure.py` reads RAM and the DWT over the debug probe, so it needs
`arm-none-eabi-nm` and `probe-rs` in the dev shell and stops the harness from
sharing the probe at the same time (run nothing else on that stick). It writes
`DEMCR.TRCENA` on the stick, which lasts until the next reset. The idle
fraction's standard error is about 0.5 / sqrt(N) for N samples.

Metrics that need a firmware change (CRC counts, heap statistics, a watchdog, a
fault-injection hook) are listed as unmeasurable above; each is a candidate for
its own run once the counter exists.

## Stick one is the v2 (SF8, 10 runs each)

<!-- markdownlint-disable MD013 MD060 -->

| Metric | v3 as stick one | v2 as stick one |
|---|---:|---:|
| `link_one_to_two_Bps` / `link_two_to_one_Bps` | 348.9 / 348.3 | 348.2 / 348.8 |
| `frame_latency_median_s` | 0.7285 | 0.733 |
| `cmd_rtt_median_s` / `cmd_rtt_p95_s` | 0.1227 / 0.1257 | 0.1229 / 0.1256 |
| `boot_enumerated_s` / `boot_ready_s` | 0.400 / 1.018 | 0.400 / 0.509 |
| `resume_unread_port_s` | 0.7335 | 0.731 |
| `resume_buffer_exhaustion_s` | 0.7425 | 0.751 |
| `resume_unframed_bytes_s` | 0.772 | 0.7745 |
| `resume_usb_fresh_frame_s` (far stick suspended) | 0.735 (v2) | 0.730 (v3) |
| `frames_lost_at_freq_change`, `tlm_lost_updates` | 0, 0 | 0, 0 |
| `rssi_dbm` / `snr_db` | -13 / 15 | -12 / 13 |
| stack used, stick one | 4604 B | 4576 B |
| `rg100_max_time_us` | 2000 | 4000 (±500; 2 ms resolution) |

<!-- markdownlint-enable MD013 MD060 -->

The v2 as stick one matches the v3 within noise everywhere but boot to ready
(0.51 s against 1.02 s) and the rate group's max time.

## Baselines for the Rust spike (#74)

Taken on the CI images of `b7dba1e700ae` unless stated.

- **Rate.** SF8: 348.9 / 348.3 B/s with the v3 as stick one, 348.2 / 348.8 with
  the v2 (ceiling 355.9). SF7: 606.8 / 604.3 (ceiling 628.6). #74's criterion
  of 607.1 / 604.5 is the SF7 figure; decide the spreading factor, then pick
  the matching row.
- **Image size, v2.** `arm-none-eabi-size`: text 440044, data 4460, bss 238542
  (flash 444504 B, `zephyr.bin` 444516 B). Static RAM 243002 B of 532480 B of
  SRAM, so 289478 B are free before the heap and stacks. The v3 is 458752 B
  flash and 241503 B static RAM.
- **Lines of firmware code, v2.** Project code: `FprimeZephyrReference` 1741,
  v2 board files 137, `prj.conf` 124 (2002 lines), plus 584 lines of patches
  to upstream libraries. Linked third-party sources: `fprime-zephyr` 3908
  lines; the F Prime modules the build links (`lib/static/*.a`) hold at most
  63629 lines (counted by module directory, so an upper bound). Zephyr itself
  is not counted.
- **Build time.** Local, on a Mac: v2 clean `generate` 16 s plus `build` 29 s
  (36 s with ccache off), 2 to 3 s after editing one source file. CI's v2 build
  job: median 153 s over the last 11 successful runs, 258 s on the cold push to
  `main`. Slow builds are CI setup, not compilation.
- **GDS session.** `research/bench/gds-session/` holds the raw bytes of a fixed
  session (5 `NO_OP`, `NO_OP_STRING`, `SET_FREQ`, 4 s of telemetry) on the
  control port, recorded with `strace` on the GDS (see
  `test/one-board/session_measure.py`). `python research/gds_session_check.py`
  verifies it: 9 TC frames (SCID 0x44, VCID 1, bypass, CRC-16/CCITT-FALSE
  checked), and 28 TM frames of 1024 bytes, each ending in the same CRC-16,
  separated by 0x44 idle fill. The dictionary the GDS loaded is the CI build's
  `ReferenceDeploymentTopologyDictionary.json`, sha256
  `f040cd55fd0785b1266e200091f687a8d2b0a561c42208678d759ced5ec27d95`
  (182283 bytes). The GDS writes nothing to `sent.bin`, which is why the tap is
  needed. The stick also logs a `PrmIdNotFound` warning for each parameter at
  every boot: it has no parameter file, so every parameter is its default.

## Cycle counts

Issue #74's item 11 compares cycles per call of the Rust hot paths with the current
firmware's. Tried on the bench, and unresolved:

- `DWT_CYCCNT` counts on the v3 (it advanced about 20 million a second when read
  over the probe) but reads 0 on the v2 after setting `DEMCR.TRCENA` and
  `DWT_CTRL.CYCCNTENA` over the probe, so on the RP2350 the firmware has to
  enable it, or the 1 MHz `TIMER0` stands in (a microsecond is about 150
  cycles, too coarse for small calls). That is a finding for #74's item 11,
  as the issue anticipates.
- Entry and return breakpoints with `probe-rs gdb` did not work: after the
  first hit the stub reported the same stop with an unchanged clock, so the core
  was not resuming. OpenOCD (`openocd/` in the repo) is untried.
- The C++ symbols to time are `Svc::Ccsds::TmFramer::dataIn_handler`,
  `Utils::crc32_ieee802_3_update` and `Svc::FrameAccumulator::processRing`.

So the current firmware has no cycle baseline. Take it with the Rust harness
(item 11) on both builds, or with an instrumented C++ build, rather than from
the probe.

## Gaps left for the Rust version

Not baselined, because each needs a firmware hook or hardware the bench lacks,
and the hooks are wasted work on the C++ that #74 may replace: CRC and header
error counts, watchdog resets, injected radio errors, worst-case interrupt
latency, radio idle power, heap drift, direct RX to TX turnaround, on-target
cycles per call, and CPU idle on the RP2350. The Rust firmware should expose a
counter or a pin for each.

## Proposed triage of #73

A proposal, not a decision. It rests on the baselines above.

<!-- markdownlint-disable MD013 MD060 -->

| Run | Proposal | Why |
|---|---|---|
| 1 Throughput (#72) | done | decide SF7 or SF8 before the next run |
| 2 Latency and turnaround | accept | latency is baselined; turnaround stays derived (14 ms a frame, 2% of the period) until a firmware or analyser measure exists |
| 3 Recovery per fault | drop as a run, keep as a guardrail | every fault resumes within 45 ms of one frame's latency, so there is nothing to speed up; `fault_measure.py` guards runs 1, 2 and 4 |
| 4 Command latency and telemetry drop | accept, latency only | telemetry loss baselines at 0 |
| 5 CPU, RAM, stack, buffers | accept | baselined on both chips; the CPU idle figure covers the v3 only |
| 6 Soak | accept, last | a 48.7 minute baseline had 0 failures; the 4 hour run is the real test |
| 7 RSSI, SNR, CRC | split | RSSI and SNR already exist in telemetry and are baselined (-13 dBm, 15 dB); only the CRC counter needs firmware, so defer it to the Rust port |

<!-- markdownlint-enable MD013 MD060 -->
