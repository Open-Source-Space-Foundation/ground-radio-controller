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
is SF8; the earlier SF7 figures in `BEST.json` came from a local edit.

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
| Stack high-water marks | measured | `two-board/probe_measure.py`: `CONFIG_INIT_STACKS` fills stacks with 0xAA; the shortest untouched run at the base of a thread stack, read over the probe. STM32 only | v3: 4604 B used of an 8192 B stack, 3588 B free (±0.5) |
| Peak buffer use | measured | `headroom_measure.py`: uplink queue depth peak, `commsBufferManager.HiBuffs`, `NoBuffs` after a 16-frame burst. The data buffer managers report no telemetry | queue 15 of 17; comms buffers 2; 0 with no buffer |
| CPU idle fraction | measured | `probe_measure.py`: DWT PC samples, share inside `arch_cpu_idle`. STM32 only | v3: 0.950 idle (±0.03), 0.923 streaming (±0.012) |
| CPU idle, RP2350 stick | unmeasurable | PCSR reads 0xFFFFFFFF whether the core sleeps or not, and the probe is intermittently unreachable | n/a |
| Boot to ready | measured | `one-board/command_measure.py`: probe reset to USB enumerated, and to an answered NO_OP | 0.400 s enumerated; 1.018 s (±0.25) ready |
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
