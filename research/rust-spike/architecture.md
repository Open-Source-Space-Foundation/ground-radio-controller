# Radio stick software architecture (Rust and Embassy)

Builds on the featureset review (`featureset-review.md`) for #74. It covers
where the interfaces sit, how data flows through the firmware, the tasks and
their timing budget, the state machines, startup, configuration, memory,
reproducible builds, how the HIL bench builds and flashes the port, where the
instrumentation lives, how it is tested, and the open design questions to
settle before code is written. It is for review, like the featureset review.

## 1. Shape: a pure core, thin tasks at the edge

The stick has four jobs: relay, retune, enter BOOTSEL, and talk to the GDS.
Today a 1 kHz tick drives about 20 F Prime components that do these jobs. The
port splits them into two layers:

- **Portable, hardware-free modules.** They make every protocol and policy
  decision. They take bytes and time as input and return frames, commands and
  reports. No I/O, no `async`, no allocation.
- **Embassy tasks.** Each task owns one peripheral. It feeds bytes into the
  core and carries out what the core returns.

This puts all the logic the HIL suite cares about on the host, where it can be
tested: frame detection, the 248-byte limit, CRC, TM framing, the bootloader
arm window. The recorded `research/bench/gds-session/*.bin` files serve as
golden fixtures. The criterion benches (scope item 10) measure the same
functions the tests cover.

## 2. Crates

```text
grc-ccsds     no_std, no alloc. CRC-16/CCITT, TC frame detection and parsing,
              space packets, TM frame building.
grc-fprime    no_std. F Prime packet encode and decode (command, event,
              telemetry) and the generated dictionary IDs.
grc-stick     no_std. The stick's behavior: relay policy, command dispatch,
              bootloader state machine, the chip id and what comes of it
              (serial, bootloader key), configuration constants.
grc-radio     The Radio trait (with `init`), the link's chip-neutral LoRa
              settings, the SX126x adapter (a thin driver), the E22-400M30S
              module (its band and its SX126x settings) and a host fake.
grc-board     What the boards share: the control, data and radio tasks as
              generic functions over an explicit `Bus`, the `Board` value a
              board hands them (chip id, frequency range, optional
              bootloader entry), the fault handlers, the USB identity, the
              tracing-to-RTT subscriber, and macros for the version and the
              task wrappers. Its tests run on the host against the fake
              radio.
grc-board-v2  The v2 binary (RP2350): clocks, pin map, USB driver, reset and
              BOOTSEL.
grc-board-v3  The v3 binary (STM32U575): the same for the v3.
```

Each crate depends only on the ones listed before it, except the board
crates, which depend on all of them. Embassy tasks cannot be generic, so each
board spawns thin wrappers that fix its USB driver type (`board_tasks!`).
`crates/boards.toml` holds what the build tooling needs per board (crate,
probe-rs chip, UF2 family).

## 3. Interfaces

### 3.1 Interfaces to add

<!-- markdownlint-disable MD013 MD060 -->

| Interface | Shape (sketch) | What it hides | Why it earns its place |
| --- | --- | --- | --- |
| **TC frame detector** (data port) | `push(&mut self, bytes) -> impl Iterator<Item = Detected>`, where `Detected` is `Frame(&[u8])` or `Oversize(len)` | Byte-by-byte slide, header match with any SCID and VCID, length ≤ 248, CRC-16 check, silent discard of junk | Five HIL tests pin its behavior. The deepest module in the stick |
| **Control uplink** (`if00` in) | `push(&mut self, bytes) -> Option<Result<Command, CmdRejection>>` | TC deframe (SCID 0x44), space packet unwrap, opcode lookup, argument decode | `InvalidCommand` and `MalformedCommand` come from one place |
| **TM downlink** (`if00` out) | `record(&mut self, Report, now)` and `poll(&mut self, now) -> Option<&[u8; 1024]>` | Per-APID sequence counts, packing packets into a frame, the 10 ms flush, 0x44 idle fill, CRC | The current time is passed in, so the flush deadline can be tested without waiting |
| **Radio** | `async send(&mut self, payload) -> Result`, `async recv(&mut self, buf) -> Result<RxMeta>`, `async set_frequency(&mut self, hz) -> Result` | Chip driver, modem config, BUSY handling, TCXO, RF switch | The v3 has the same SX1268 (E22-400M30S), so the same driver runs on both boards; the host fake is the second adapter |
| **Board** | `chip_id() -> [u8; 8]`, `reset_to_bootsel() -> !`, `reset() -> !` | HWINFO and ROM calls per chip family | RP2350 now, STM32 next. Makes the bootloader key derivation testable |

<!-- markdownlint-enable MD013 MD060 -->

The 4-byte LoRa header and the rejection of packets shorter than 4 bytes sit
**above** the `Radio` trait, in `grc-stick`. They are link protocol, not chip
behavior, and the v3 adapter must not repeat them.

### 3.2 Interfaces not to add

- **A trait over CDC ACM.** The USB tasks are thin glue around `embassy-usb`,
  and the HIL suite already covers them. A byte-pipe trait would have one
  adapter, which makes it a hypothetical seam.
- **A component and port framework.** Typed enums and bounded channels connect
  the tasks. Nothing in the stick needs F Prime's dynamic wiring.

## 4. Data flow

<!-- markdownlint-disable MD013 -->

```text
                   ┌──────────────── data port (if02) ────────────────┐
usb_data_rx ──► TcFrameDetector ──► FramePool(17) ──► UPLINK Channel<Frame,16> ──┐
                    │ Oversize / NoBuffer                                         ▼
                    ▼                                                  radio task (sole owner)
               REPORTS Channel ◄── SendFailed / AllocationFailed ◄──── send, 5 ms re-arm, recv
                    │                                                             │ strip header,
                    │                                                             │ reject < 4 B
                    │                                DOWNLINK Channel<Packet,2> ◄─┘ try_send:
                    │                                         │                     drop if full
                    │                                usb_data_tx ──► if02
                   ┌┴─────────────── control port (if00) ──────────────┐
usb_ctrl_rx ──► ControlUplink ──► Dispatcher ──┬─ CMD_NO_OP: reply at once
                                               ├─ SET_FREQ: range check, then
                                               │    RADIO_CMD Channel + oneshot reply
                                               └─ ARM / TRIGGER ──► bootloader state machine
                    ▼
usb_ctrl_tx: TmDownlink.record(report), poll(now) at least every 10 ms ──► if00

Telemetry: the latest value of each channel plus a changed flag, sent on the
next TM flush after it changes (§4.2).
```

<!-- markdownlint-enable MD013 -->

### 4.1 Rules

- **One owner per peripheral.** Only the radio task touches the SX126x.
  `SET_FREQ` reaches it as a message and waits on a oneshot for `OK` or
  `EXECUTION_ERROR`. No lock is held across an `await`. The radio loop is a
  `select` over the next uplink frame, a radio command, RX done, and the 5 ms
  re-arm timer. That replaces `k_work_delayable` and the `m_rx_pending` flags.
- **Every path has a named drop policy, and every drop is counted:**

  <!-- markdownlint-disable MD013 MD060 -->

  | Path | When full | Visible as |
  | --- | --- | --- |
  | Uplink frame pool | No buffer: raise the event, keep the bytes in the detector | `NoBufferAvailable` |
  | Radio send | Drop the frame, keep the queue running | `SendFailed`, `SendFailures` |
  | Downlink channel | `try_send` fails: drop the whole packet, the radio never waits on USB | the downlink no-buffer event |
  | USB data TX | Host not reading: the channel above fills and drops; a frame is never split | (same) |
  | Reports channel | Drop the report | a counter in `Stats`, logged over RTT |

  <!-- markdownlint-enable MD013 MD060 -->

- **Static allocation only.** `StaticCell` and fixed arrays, no heap. Every
  loop that does not walk a fixed collection is bounded by a channel receive
  or a timer.
- **Input never panics.** Malformed bytes on either port produce an event or
  a silent discard, as today. A panic means a broken invariant: it logs over
  RTT and resets, and the HIL suite sees the reset as re-enumeration. Fuzz
  `grc-ccsds` and `grc-fprime` to hold this.

### 4.2 Telemetry on change

There is no telemetry interval. Each channel keeps its latest value and a
changed flag. On each TM flush (at most every 10 ms), the TM downlink sends
every changed channel once, in its own `FW_PACKET_TELEM` packet, and clears
the flags. A channel that changes many times between flushes goes out once
with its latest value.

- The rate is capped at one packet per channel per flush, so at most 100 TM
  frames a second however busy the link is. In practice the link sets it:
  most channels change only when a LoRa packet moves (about 2–3 a second
  each way at the current rate).
- Values reach the GDS within 10 ms instead of up to 1 s.
- The 1 Hz sampling task goes away.
- Control-port traffic now grows with link activity instead of staying flat.
  When nobody reads `if00`, the reports drop policy covers it.

Check whether `headroom_measure` needs a value every second (for example the
uplink queue depth at rest). If it does, also resend each channel at least
once every N seconds.

### 4.3 Commands

- **One at a time, in arrival order.** `usb_ctrl_rx` decodes and dispatches
  each command before it reads the next. While a command waits, later bytes
  stay in USB (the endpoint NAKs), so nothing is lost and nothing reorders.
- **Event order per command**, as today: `OpCodeDispatched`, then any
  events the handler raises, then `OpCodeCompleted` or `OpCodeError`.
  Arguments match today's dictionary.
- **`CommandsDispatched`** counts commands that reach a handler. Unknown
  opcodes (`InvalidCommand`) and undecodable arguments (`MalformedCommand`)
  are not counted, as today.
- **`SET_FREQ` waits on the radio**, with a ceiling. The radio task handles
  the command between frames, so the wait is at most one frame's air time
  (about 395 ms) plus the retune. The dispatcher's wait is bounded at 2 s; if
  it expires, the command answers `EXECUTION_ERROR`.
- **A successful `TRIGGER_BOOTLOADER` sends no command response**, as
  today. The stick resets into BOOTSEL instead (§6.3).

### 4.4 Event throttling

Three radio events are throttled today (`throttle 2` in `LoRa.fpp`): each is
sent at most twice, then suppressed until the throttle is cleared. The port
keeps this, so a bad link cannot flood the control port with warnings.

<!-- markdownlint-disable MD013 MD060 -->

| Event | Severity | Throttle | Cleared when |
| --- | --- | --- | --- |
| `SendFailed(status)` | WARNING_HI | 2 | a send succeeds |
| `ConfigurationFailed(mode)` | WARNING_HI | 2 | a send succeeds |
| downlink no-buffer (`AllocationFailed(size)` today) | WARNING_HI | 2 | a downlink packet is delivered (today: never, so it stays silent until reboot) |

<!-- markdownlint-enable MD013 MD060 -->

Counters are never throttled: `SendFailures` counts every failure. The
throttle is a small value type in `grc-stick` (`count`, `limit`) with
`should_emit()` and `clear()`, tested on the host. `NoBufferAvailable` and
`FrameDetectionSizeError` are not throttled today, and the tests check them
one by one, so they stay unthrottled.

## 5. Tasks, executors and timing

### 5.1 Tasks

<!-- markdownlint-disable MD013 MD060 -->

| Task | Owns | Waits on |
| --- | --- | --- |
| `usb_device` | `embassy-usb` device | USB interrupt (runs the stack) |
| `usb_data_rx` | data CDC ACM OUT, the TC frame detector, the frame pool | host bytes on `if02` |
| `usb_data_tx` | data CDC ACM IN | `DOWNLINK` channel |
| `usb_ctrl_rx` | control CDC ACM OUT, the control uplink, the dispatcher, the bootloader state machine | host bytes on `if00` |
| `usb_ctrl_tx` | control CDC ACM IN, the TM downlink | `REPORTS` channel, the 10 ms flush deadline |
| `radio` | SPI1, the SX126x pins, DIO1 | `UPLINK`, `RADIO_CMD`, DIO1, the re-arm timer |

<!-- markdownlint-enable MD013 MD060 -->

DIO1 needs no interrupt handler of our own: the radio task awaits the pin
edge (`Input::wait_for_rising_edge`, or `lora-phy`'s wait on DIO1), and the
executor wakes it.

### 5.2 Timing budget

The rate target leaves little room. The spike targets SF7 and SF8, so the
numbers below are for SF7. One max-size frame (252 B payload, SF7,
BW 125 kHz, CR 4/5, preamble 8, explicit header, CRC on) is 385.25 symbols of
1.024 ms, so **394.5 ms on air** (696.8 ms at SF8, a ceiling of about
356 B/s). At SF7 that gives the 628.6 B/s ceiling for 248 B of TC frame.
Today's 607.1 B/s means about **14 ms per frame** goes to everything else:
loading the frame over SPI, configuring the modem, switching TX and RX, and
scheduling. P2 measured the same overhead at SF7 and SF8, so the same 14 ms
applies to both; the Zephyr baseline at SF8 is still to measure.
The port must spend no more than that.

Known costs inside the 14 ms:

- **SPI load of the frame.** 256 B at 562.5 kHz is about 3.6 ms. A faster
  SPI clock is the biggest lever, if the board wiring allows it.
- **Modem configuration on every send.** Today `lora_config` runs before
  each TX. Configuring only when a setting changes is the second lever.
- **Task scheduling.** Microseconds, if no task holds the executor for long.

### 5.3 Executors

Start with **one thread-mode executor** for all tasks. Every task's work per
poll is short (microseconds), so the radio task never waits long for its
turn. Measure the gap between TX done and the next TX start with the cycle
counter (§12). If scheduling takes a visible share of the 14 ms, move the
radio task to an `InterruptExecutor` at a higher priority. That is a change
to `main` only, because the radio task shares nothing but channels.

## 6. State machines

### 6.1 Radio task

<!-- markdownlint-disable MD013 MD060 -->

| State | Input | Action | Next state |
| --- | --- | --- | --- |
| Listening | uplink frame | stop RX, prepend header, send | Sending |
| Listening | packet received | reject if < 4 B, strip header, `try_send` to `DOWNLINK`, update RSSI and SNR | Listening |
| Listening | `SET_FREQ` | stop RX, set frequency, start RX, reply | Listening |
| Sending | TX done | add to `BytesSent`, clear throttles | ReArmWait (now + 5 ms) |
| Sending | TX error or timeout | drop frame, count, `SendFailed` (throttled) | ReArmWait (now + 5 ms) |
| ReArmWait | uplink frame | send | Sending |
| ReArmWait | `SET_FREQ` | set frequency, start RX, reply | Listening |
| ReArmWait | deadline | configure RX, start RX | Listening |
| ReArmWait | RX start fails | `ConfigurationFailed(Receive)` (throttled), new deadline | ReArmWait |
| any | 10 RX start failures in a row | panic (RTT log, reset) | — |

<!-- markdownlint-enable MD013 MD060 -->

A send is one `await`, so a `SET_FREQ` that arrives during it waits for the
next state, which keeps "between frames". The RX retry is new: today a failed
re-arm leaves the radio deaf until the next send or command. The retry is
bounded at 10 attempts (50 ms); after that the reset is the recovery.

### 6.2 Bootloader

The state is `Disarmed` or `Armed { until }`. Time comes in as a value. The
key is the last 4 bytes of the chip ID, big-endian. A key of 0 is never
accepted (fail closed when the ID can't be read).

<!-- markdownlint-disable MD013 MD060 -->

| State | Command | Result | Response | Next state |
| --- | --- | --- | --- | --- |
| any | `ARM` or `TRIGGER`, wrong key | `KeyRejected(key, expected)` | `VALIDATION_ERROR` | Disarmed |
| any | `ARM`, right key | `BootloaderArmed(30)` | `OK` | Armed (now + 30 s) |
| Disarmed, or Armed after `until` | `TRIGGER`, right key | `BootloaderNotArmed` | `EXECUTION_ERROR` | Disarmed |
| Armed before `until` | `TRIGGER`, right key | `EnteringBootloader` | none | Triggering (§6.3) |

<!-- markdownlint-enable MD013 MD060 -->

`KeyRejected` reports the expected key, as today. The key is the USB serial
number, so it guards against an accident, not an attacker.

### 6.3 Reset ordering

`EnteringBootloader` must reach the GDS before the stick drops off USB. Today
a fixed 500 ms delay covers it. The port makes the ordering explicit:

1. The dispatcher records `EnteringBootloader` and sends a reset request to
   `usb_ctrl_tx`.
2. `usb_ctrl_tx` flushes the TM frame at once and writes it to `if00`.
3. When the write completes (the last packet is taken by the host), it calls
   `Board::reset_to_bootsel()`.
4. A 500 ms deadline caps steps 2–3. If the host is not reading, the stick
   resets anyway: the operator asked for a reset, and an unread port must
   not block it.

A panic uses the same path with `reset()`, but logs over RTT only. It does
not wait for USB.

## 7. Startup

1. Reset, clocks, `embassy_rp::init`.
2. Read the chip ID once and derive the USB serial string and the bootloader
   key from it.
3. Log the version over RTT (§10).
4. Spawn the USB tasks. The stick enumerates and the control port answers
   **before** the radio starts, so the BOOTSEL flow works even when the
   radio does not. Remote reflash is the fix for a bad radio build.
5. Spawn the radio task: drive `RF_PWR_EN` high, pulse reset, wait for BUSY,
   start the TCXO on DIO3 (1.8 V, 4 ms), calibrate, configure the PHY at
   437.4 MHz, start RX.
6. If radio init fails, retry 3 times with 100 ms between attempts. After
   that the radio task stays **Failed**: it drops uplink frames (counted in
   `SendFailures`), answers `SET_FREQ` with `EXECUTION_ERROR`, and raises
   `ConfigurationFailed` (throttled) on each dropped frame. An event raised
   at boot would be lost, because the GDS is not connected yet; raising it
   on use makes it visible when someone tries to use the radio. It does not
   panic, because a reset loop would also block the BOOTSEL flow.

## 8. Configuration

Every value is a compile-time constant. The stick has no filesystem, and the
review drops `PrmDb`. Each group is one `const` struct, so a later board crate
overrides only the board group.

<!-- markdownlint-disable MD013 MD060 -->

| Group | Values | Crate |
| --- | --- | --- |
| Radio PHY (must match peers, §4 of the review) | 437.4 MHz at boot; SF7 and SF8 (a build or runtime setting, not a constant); BW 125 kHz TX and RX; CR 4/5; preamble 8; explicit header; payload CRC on; IQ not inverted; private sync word (read the exact register value Zephyr writes) | `grc-stick` |
| Link framing | 4-byte all-zero header; max LoRa payload 252 B; max TC frame 248 B | `grc-stick` |
| Radio timing | RX re-arm delay 5 ms; TX-done timeout | `grc-stick` |
| Buffering (test-visible) | 16 queued + 1 in flight = 17 uplink frames; downlink depth 2 | `grc-stick` |
| Control protocol | SCID 0x44; TM frame 1024 B; idle fill 0x44; flush within 10 ms; APIDs; VCID | `grc-ccsds`, `grc-fprime` |
| Dictionary | Opcodes, event IDs and severities, channel IDs | generated (§15, Q1) |
| Timing ceilings | `SET_FREQ` reply wait 2 s; reset flush deadline 500 ms; RX re-arm retries 10; radio init retries 3, 100 ms apart; event throttle 2 | `grc-stick` |
| Bootloader | Arm window 30 s; trigger delay 500 ms; key = last 4 bytes of the chip ID, big-endian | `grc-stick` |
| Board v2 radio | `SET_FREQ` range: the E22-400M30S band, about 410–493 MHz (confirm against the datasheet); SPI1 at 562.5 kHz; NSS GPIO9, RESET GPIO6, BUSY GPIO14, DIO1 GPIO15, TXEN GPIO21, RXEN GPIO20, RF_PWR_EN GPIO18 high at boot; DIO3 TCXO 1.8 V, 4 ms; rx-boosted; 23 dBm; BUSY wake-up delay; idle in `STDBY_XOSC` | `grc-board-v2` |
| USB identity | VID 0x0028, PID 0x000F; manufacturer "F Prime", product "Ground Radio Controller"; serial = chip ID in hex; 100 mA; no remote wakeup | `grc-board-v2` |

<!-- markdownlint-enable MD013 MD060 -->

The buffering values are pinned by `UPLINK_FRAME_BUFFERS = 17` in the tests.
Their doc comments must say so.

## 9. Memory budget

All memory is static, so the budget is known at link time. Estimates, to be
replaced by measured numbers (`cargo size`, the linker map) in the spike
report:

<!-- markdownlint-disable MD013 MD060 -->

| Item | Bytes (estimate) |
| --- | ---: |
| Uplink frame pool, 17 × 248 B | 4,216 |
| TC frame detector ring (largest frame + one USB packet, rounded up) | 512 |
| Downlink channel, 2 × 252 B, plus the packet being written to USB | 756 |
| Radio TX and RX buffers | 512 |
| Control uplink buffer (largest kept command frame, rounded up) | 256 |
| TM frames, one filling and one being written, 2 × 1024 B | 2,048 |
| Reports channel, 32 entries | about 1,024 |
| USB device and CDC ACM state, descriptors | about 1,024 |
| Task futures (all six tasks) | 8,192–16,384, measured |
| RTT up buffer (4 KiB today, drop mode) | 4,096 |
| Main stack | 16,384 |
| **Total** | **about 39–47 KiB** |

<!-- markdownlint-enable MD013 MD060 -->

That compares with 238,542 B of static RAM today. Flash is measured, not
estimated. The `tracing` layer's flash and RAM cost is reported separately
by building with and without the `tracing` feature (§12).

## 10. Build reproducibility and version

The same commit always builds the same binary, byte for byte. The firmware
version is the full commit hash and nothing else. A build from a tree with
uncommitted changes uses `<hash>-dirty` (for now), so it never claims a clean
commit's hash. The same dirty tree still builds the same binary.

- **No build-time inputs besides the source.** No timestamp, build host,
  user, dirty flag or `git describe` count goes into the binary.
- **The hash comes from the build system, not from `.git`.** The flake passes
  `self.rev` (or `self.dirtyRev` for a dirty tree) to the build as an
  environment variable, read with `env!` in `grc-board-v2`. A build outside
  Nix reads `git rev-parse HEAD` in the Makefile and passes the same
  variable. Without the variable the build fails rather than embedding a
  placeholder.
- **Pinned inputs.** `rust-toolchain.toml` pins the compiler, `Cargo.lock` is
  committed, and the flake lock pins everything else.
- **No paths in the binary.** Panic locations and debug info would otherwise
  embed the build directory. Use `--remap-path-prefix` (or Cargo's
  `trim-paths` once it is stable) so the binary is the same from any
  checkout.
- **Checked in CI.** CI builds the release binary twice, in two different
  directories, and fails if the hashes differ.
- **Where the version appears.** One RTT line at boot (`version=<hash>` as a
  `tracing` field), and the same string in a fixed static in flash, so a
  probe attached after boot can still read it. `bcdDevice` stays unused for
  now. Add it only if sticks in the field must be identified without a
  probe.

## 11. Bench integration

The HIL suite reaches the stick only through `test/bench.py`. Today
`build_images` runs `fprime-util generate` and `build` per distinct `build`
name in `bench.toml`, then copies `build-artifacts/` to
`hil-images/build-artifacts-<build>/`. Flashing, `attach` and `gdb` read
`zephyr.elf`, `zephyr.uf2` and the dictionary at
`zephyr/fprime-zephyr-deployment/dict/ReferenceDeploymentTopologyDictionary.json`
from that directory.

- **Repo layout.** A Cargo workspace at the repo root (`Cargo.toml`,
  `Cargo.lock`, `rust-toolchain.toml`), one top-level directory per crate,
  as in the tokio repos. It lives next to `FprimeZephyrReference/` during the
  spike. Neither build reads the other's files.
- **A new build kind.** A `bench.toml` build name for the port (for example
  `rust-v2`) makes `build_images` run `nix build .#firmware-v2` instead of
  `fprime-util`. The flake output holds the ELF, the UF2 (from `picotool
  uf2 convert`, already in the flake) and the dictionary.
- **Same file names for the spike.** `build_images` copies the outputs to
  the paths above, so flashing, `attach`, `gdb` and the tests change in one
  function only. Renaming `zephyr.elf` is left for after the go decision.
- **Mixed bench.** Each stick names its own build, so stick one runs
  `rust-v2` while the v3 peer keeps its F Prime build, as the success
  criteria need.
- **RTT.** `probe-rs attach` decodes `defmt` from the ELF, so `make attach1`
  works unchanged. `make gdb1` needs only the ELF.
- **CI.** CI builds both images, plus the reproducibility check (§10).

## 12. Instrumentation

- **tracing.** The portable crates emit `tracing` events behind a `tracing`
  feature, with typed fields (`frame_len`, `freq_hz`, `rssi`). On the host,
  tests install `tracing-subscriber`. On the stick, a small subscriber in
  `grc-board-v2` forwards events over `defmt-rtt`. Building with and without
  the feature gives its flash and RAM cost (§9). If no workable subscriber
  exists, that is a finding, and `defmt` is the fallback on the stick only.
- **Cycle counts (scope item 11).** A second binary in `grc-board-v2`,
  `bench-cycles`, runs each benchmarked hot path N times between reads of the
  Cortex-M33 cycle counter (`DWT::cycle_count()`), and logs cycles per call
  as `tracing` events. It is a separate binary, so the shipped image stays
  unchanged and reproducible. The same harness measures the TX-to-TX gap
  for §5.3.
- **Stack headroom.** `probe_measure.py` scans F Prime thread stacks,
  painted 0xAA, near the start of RAM. The port has one main stack. Paint it
  at reset (a pre-init hook or `cortex-m-rt`'s stack painting) and change
  the scan to read that one region: a test change, listed in §13.
- **CPU idle.** `probe_measure.py` samples the PC for `arch_cpu_idle` on
  STM32 sticks only, so the v2 port needs no idle symbol. For the v3, run
  the thread-mode executor's loop with a named, non-inlined idle function
  that executes `WFE`.

## 13. Testing

<!-- markdownlint-disable MD013 MD060 -->

| Layer | What | How |
| --- | --- | --- |
| `grc-ccsds` | Detector: junk discarded, oversize reported, frames split across pushes, back-to-back frames | Unit tests, one behavior each |
| `grc-ccsds` | Detector and TM frames never panic; any frame wrapped in junk is found; TM frames round-trip | Property tests (`proptest`), and `cargo fuzz` targets for the detector and the control uplink |
| `grc-fprime` | Decode the 7 recorded GDS commands from `tc-from-gds.bin` | Golden fixture |
| `grc-fprime` | TM frames decode as the GDS decodes them | Run `research/gds_session_check.py` on frames the port builds. Compare structure, not bytes: the recording has console text and other timestamps |
| `grc-fprime` | Generated dictionary IDs and names equal today's for every kept item | One test against the old dictionary, so the HIL tests' names stay valid |
| `grc-stick` | Bootloader table (§6.2), throttle (§4.4), radio task table (§6.1) with the fake radio, the flush deadline | Unit tests, time passed in as a value |
| Board | Everything the tasks do | The HIL suite, unchanged except as below |

<!-- markdownlint-enable MD013 MD060 -->

Behavior changes and the tests they touch:

<!-- markdownlint-disable MD013 MD060 -->

| Change | Test change |
| --- | --- |
| Out-of-range `SET_FREQ` returns `VALIDATION_ERROR` | One new one-board test |
| Telemetry sent on change, not every second | `headroom_measure` only if it needs a value every second (Q7) |
| Logs go to RTT only, `if00` is binary | None; `test/README.md` text |
| `CMD_NO_OP_STRING` dropped | `command_measure.py` switches to `CMD_NO_OP` |
| One painted main stack | `probe_measure.py` stack scan |
| Downlink no-buffer throttle cleared on delivery | None |
| RX re-arm retried, then reset | None |

<!-- markdownlint-enable MD013 MD060 -->

## 14. Tooling

The build is Cargo, run inside the Nix flake. The checks below run under
`nix flake check` locally and in CI. Scope item 8 asks for a workspace "in
the manner of the tokio repos", so §14.8 compares this plan with what
`tokio-rs/tokio` uses.

### 14.1 Formatting

- `rustfmt`, from the toolchain pinned in `rust-toolchain.toml`. A
  `rustfmt.toml` with stable options only, so formatting never needs a
  nightly.
- `taplo` for the TOML files (`Cargo.toml`, `bench.toml`,
  `rust-toolchain.toml`).
- Both run as pre-commit hooks, so `make fmt` stays the one command. Clippy
  stays out of pre-commit; it is too slow there.

### 14.2 Linting

`clippy` with `RUSTFLAGS=-Dwarnings`. Lints live in `[workspace.lints]`
(scope item 8), so the five crates share one list. Beyond the defaults, the
lints that enforce this design's rules:

<!-- markdownlint-disable MD013 MD060 -->

| Rule | Lints | Crates |
| --- | --- | --- |
| Input never panics (§4.1) | `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `arithmetic_side_effects`, `cast_possible_truncation` | `grc-ccsds`, `grc-fprime`, `grc-stick` |
| Never discard an error | rustc `unused_must_use = "deny"`; clippy `let_underscore_must_use`, `let_underscore_untyped` | all |
| No unsafe outside the board | `#![forbid(unsafe_code)]` | the portable crates |
| Unsafe in the board is justified | `unsafe_op_in_unsafe_fn`, `undocumented_unsafe_blocks` | `grc-radio`, `grc-board-v2` |
| Bounded stack (async futures grow quietly) | `large_futures`, `large_stack_frames`, `large_stack_arrays` | all |
| Documented public items (scope item 8) | `missing_docs`, `missing_errors_doc`, `unreachable_pub` | all |

<!-- markdownlint-enable MD013 MD060 -->

`arithmetic_side_effects` is the lint that would have caught today's
`size - 4` underflow on a short LoRa packet. It is noisy, so it is on only in
the portable crates.

Also run:

- `cargo-deny`: RustSec advisories, licenses, wildcard versions, unknown
  sources.
- `cargo-machete`: unused dependencies.
- `cargo-spellcheck` on doc comments.
- A build of the portable crates for `thumbv8m.main-none-eabihf`, so nothing
  pulls in `std` unnoticed.

### 14.3 Static analysis

- **Link-time no-panic proof.** The detector's and the control uplink's
  `push` are wrapped with [`no-panic`](https://docs.rs/no-panic). The release
  build fails to link if any panic path remains, which proves §4.1's "input
  never panics". It is sensitive to optimization level, so it covers only the
  two or three functions that take outside input.
- **Stack overflow faults instead of corrupting memory.** Set the Cortex-M33
  stack limit register (`MSPLIM`) at reset, and link with `flip-link`, which
  puts the stack below `.bss`. Together they match Zephyr's MPU stack guard.
- **Size tracking.** `cargo size` and `cargo bloat` numbers in CI and in
  `results.csv`. This is also the size report in the success criteria.
- **Miri** on the portable crates' tests (pinned nightly). Our code is safe
  Rust, so it mostly checks the `unsafe` in dependencies.
- **Not used:** `cargo-call-stack` (worst-case stack depth). It needs nightly
  and handles async poorly. The painted stack (§12) and `MSPLIM` cover the
  same need at run time.

### 14.4 Formal verification

Each state machine is a pure `step(state, input, now) -> (state, actions)`,
which fits [Kani](https://model-checking.github.io/kani/), a bounded model
checker that runs on the real code. There is no separate model to drift.

<!-- markdownlint-disable MD013 MD060 -->

| Module | Property Kani proves |
| --- | --- |
| TC frame detector | For every input up to N bytes: no panic; every frame it returns has a valid CRC and length ≤ 248; a valid frame wrapped in junk is always found |
| Bootloader (§6.2) | `TRIGGER` succeeds only after a right-key `ARM` within 30 s with nothing in between; a wrong key always disarms; a key of 0 is never accepted |
| Throttle (§4.4) | At most `limit` emits between clears |
| Radio task step (§6.1) | Every `SET_FREQ` gets exactly one reply; after every send, RX is re-armed or retried; after 10 retries the next action is a reset |
| TM downlink | Every frame is 1024 B with a valid CRC; no packet is cut off |

<!-- markdownlint-enable MD013 MD060 -->

Behavior across tasks (reset ordering, the `SET_FREQ` round trip, whole
frames on the data port) is outside Kani's reach, since Kani proves one
function at a time. That is covered by **host simulation tests**: the real
tasks on a host executor with `embassy-time`'s mock time driver, the fake
radio and in-memory USB pipes, with the interleavings scripted. A Quint or
TLA+ model of the tasks would find deadlocks too, but it is a second
description of the system to keep in step with the code. Add one only if a
simulation test finds an ordering bug (Q13).

Not for the spike: deductive verifiers (Verus, Creusot, Prusti). The effort
does not pay for a code base this small. If the detector ever needs a full
functional proof, Verus is the one to try.

### 14.5 Testing tools

<!-- markdownlint-disable MD013 MD060 -->

| Tool | Use |
| --- | --- |
| `cargo-nextest` | Test runner; `cargo test --doc` runs the doctests |
| `proptest`, `proptest-state-machine` | Property tests, and random command sequences checked against a reference model of each state machine |
| `cargo-fuzz` (nightly) | Fuzz the detector and the control uplink, seeded with `tc-from-gds.bin` |
| `insta` | Snapshot tests of built TM frames and encoded packets |
| `cargo-llvm-cov` | Coverage report, not a gate |
| `cargo-mutants` | Mutation testing, to check the tests pin what they claim. Detector and state machines. Nightly, not per PR |
| `criterion` | Microbenchmarks (scope item 10) |
| `iai-callgrind` (optional) | Instruction counts, which do not vary between runs, for the autoresearch loop: the headroom is 3.4%, and wall-clock results are noisy. Linux runner only |
| `embedded-test` (optional) | `#[test]` functions run on the stick through probe-rs, to test the SX126x driver below the HIL layer |
| `bolero` (Q15) | One harness that runs as a property test, a fuzz target and a Kani proof |

<!-- markdownlint-enable MD013 MD060 -->

### 14.6 Build

- **Toolchains.** `rust-toolchain.toml` pins stable, which builds the
  firmware. A pinned nightly is used only for Miri and `cargo-fuzz`, so it
  never touches the shipped binary (§10).
- **Nix.** The flake gets the toolchain from `rust-overlay` or `fenix`,
  reading `rust-toolchain.toml`, and builds the workspace with `crane`, which
  caches dependency builds. `nix flake check` runs the per-PR checks, and CI
  runs the same command.
- **Cargo config.** `.cargo/config.toml` sets the target
  (`thumbv8m.main-none-eabihf`), `flip-link` as the linker, and
  `probe-rs run --chip RP235x` as the runner, so `cargo run` flashes and shows
  RTT. `picotool` (already in the flake) makes the UF2.
- **Bazel was considered and not chosen** (`rules_rust`). It would give
  hermetic, cached builds, but Nix and `crane` already do that here. Scope
  item 8 and most of the tools above (Miri, Kani, `cargo-fuzz`, nextest,
  `cargo-mutants`, `cargo-deny`, probe-rs as a runner, every Embassy example)
  assume Cargo, so the workspace would keep `Cargo.toml` alongside `BUILD`
  files. `rules_rust` is also pre-1.0, with a two-week window for breaking
  changes. Revisit if the rest of the organization moves to Bazel.

### 14.7 CI

<!-- markdownlint-disable MD013 MD060 -->

| On every PR | Nightly |
| --- | --- |
| `basics` gate: fmt, taplo, clippy, docs, MSRV; the other jobs wait on it | `cargo-fuzz`, 10 minutes per target |
| nextest, doctests, `cargo bench --no-run`, `cargo fuzz check` | `cargo-mutants` |
| Kani with small bounds | Kani with larger bounds |
| Miri | Coverage report |
| `no_std` target build, `no-panic` link, size report | `cargo-deny` (as tokio does) |
| Reproducibility check (§10) | |

<!-- markdownlint-enable MD013 MD060 -->

### 14.8 Comparison with tokio

From `tokio-rs/tokio`'s workflows and manifests:

<!-- markdownlint-disable MD013 MD060 -->

| Taken from tokio | Not applicable here | Where this plan differs |
| --- | --- | --- |
| `-Dwarnings` on every job | `loom`: our tasks run on one cooperative executor, with no thread interleavings to explore. Host simulation tests take its place | **Toolchain file.** Tokio has no `rust-toolchain.toml` and pins versions in CI env vars. Scope item 8 and reproducible builds need the file |
| nextest plus `cargo test --doc` | ASan and Valgrind: no heap, almost no `unsafe` | **Restriction lints.** Tokio uses none. They enforce rules tokio does not have (input never panics), so they apply only in the portable crates |
| Pinned nightly for Miri and fuzzing | `cargo-semver-checks`, `cargo-check-external-types`: no published crates | **Lint location.** Tokio sets lints as attributes in `lib.rs`; scope item 8 asks for `[workspace.lints]` |
| Miri job; `cargo fuzz check` per PR | wasm, FreeBSD and the cross-target matrix | **Kani, `no-panic`, `cargo-mutants`, `flip-link`, `MSPLIM`, Nix.** Tokio uses none; they come from firmware, the house rules and the wish for proofs |
| `cargo-deny`, `cargo-spellcheck`, MSRV job, `basics` gate | `cargo-hack --feature-powerset`: we have one or two features (`--each-feature` is cheap and kept) | |
| `deny(unused_must_use, unsafe_op_in_unsafe_fn)`, `warn(missing_docs, unreachable_pub)` | | |
| `criterion` in its own crate (`harness = false`) | | |

<!-- markdownlint-enable MD013 MD060 -->

## 15. Open questions

1. **Where do the dictionary IDs come from?** Recommended: a small
   hand-written FPP model of the subset. F Prime tooling (from `flake.nix`)
   builds it into the dictionary JSON, and `build.rs` generates Rust enums from
   that JSON. One source feeds both the GDS and the firmware. The trimmed
   dictionary also keeps operators from sending dropped commands.
   Alternative: hand-written Rust constants and a test that checks them
   against the old dictionary. That means less tooling but two sources of
   truth.
2. **What does `SET_FREQ` accept?** Decided: a frequency outside the radio
   module's band returns `VALIDATION_ERROR`, and the radio is not touched.
   Today it takes any U32 with no check (`LoRa.cpp`,
   `SET_FREQ_cmdHandler`), so this is a behavior change; the spike report
   lists it. The range is a board constant (§8). The frequency still resets
   to 437.4 MHz on reboot.
3. **How does `SET_FREQ` order against queued TX?** Today a mutex serializes
   it between frames. The port keeps "between frames": the radio task handles
   the command at its next `select`, without draining the uplink queue first.
4. **How do frame-pool exhaustion and USB backpressure interact?** Zephyr
   retries only on the next host write. Embassy can simply stop reading the
   endpoint (USB NAK), which is cleaner. But
   `test_reports_no_frame_buffer_available` needs `NoBufferAvailable` on the
   18th frame, so the pool must fail visibly before backpressure starts.
   Retrying when a buffer frees, rather than on the next write, is a small
   behavior change; check that `test_link_recovers_after_frame_buffer_exhaustion`
   still holds.
5. **Does `embassy-usb` deliver queued TX after a USB suspend and resume?**
   `test_link_delivers_after_usb_suspend` pins this behavior, and Zephyr
   needed a patch for it. This is the riskiest unknown, so prototype it
   first.
6. **Time.** Event packets carry a time base and context. Check against
   `tm-from-stick.bin` that the GDS accepts an uptime clock with the time base
   the image uses today.
7. **When is telemetry sent?** Decided: on change, grouped at the TM flush
   (§4.2). Today F Prime sends changed channels once a second.
   `headroom_measure` reads the latest value after a settle delay, so it does
   not need one every second.
8. **How does an operator tell which build a stick runs?** Decided: the
   commit hash on RTT at boot and in a static in flash (§10). `Svc.Version`
   stays dropped.
9. **Is `tracing` always on in the portable crates?** Recommended: behind a
   feature. The criterion and cycle-count benches then measure the logic, not
   the logging. This also gives the separate flash and RAM cost the success
   criteria ask for.
10. **Is a hardware watchdog in scope?** It would be a new feature, so the
    default is no. It is noted here because the panic-reset rule covers only
    faults that panic, not a hung task.
11. **How much carries over to the v3 and v5e?** `grc-ccsds`, `grc-fprime`,
    `grc-stick` and the `Radio` trait should hold everything except pins and
    the chip driver. Answered by the v3 port: Embassy supports the STM32U575's
    USB, and the v3's radio is an SX1268, not the SX1276 this question
    assumed, so the SX126x driver is reused unchanged. What changed was the
    chip, the pins and the reset path, plus one portable change: a board that
    cannot enter its bootloader (`BootloaderUnsupported`).
12. **Is a pinned nightly acceptable in CI?** Recommended: yes, for Miri and
    `cargo-fuzz` only. The firmware always builds on stable (§14.6).
13. **Cross-task model checking.** Recommended: host simulation tests first,
    and a Quint model only if they find an ordering bug (§14.4). The
    alternative is a Quint model from the start.
14. **How long may Kani run per PR?** Small bounds take seconds to a minute;
    larger bounds run nightly. #76 made CI faster, so the per-PR budget needs
    a number.
15. **One harness or three?** `bolero` runs one harness as a property test, a
    fuzz target and a Kani proof. Separate `proptest`, `cargo-fuzz` and Kani
    harnesses are more common and better documented. Recommended: separate,
    unless the duplication turns out large. Check that `bolero`'s Kani
    support is maintained before choosing it.

## 16. Step 0 findings

Recorded 2026-12-05 for step 0 of the implementation plan. Each fact names its
source. Items marked **bench** need the stick and are checked in step 1 (P1 or
P2), not here.

### 16.1 Facts the design rests on

<!-- markdownlint-disable MD013 MD060 -->

| Fact | Finding | Source |
| --- | --- | --- |
| Baselines on `main` | Merged as #78 (`e04488a`). `make bft1-main` (8 passed, 1 deselected, v2 as stick one) and `make bft2-main` (12 passed, v3 as peer) pass on `main` at `e04488a`, 2026-12-06, using the CI-built images. The Pi 4 cannot build them: the F Prime `fpp-depend` binary needs CPU features the Pi lacks, so the bench only flashes and tests | `git log origin/main` |
| v5e MCU and radio | RP2350A (same `rp2350a_m33` target as the v2) with an SX1268 (the E22-400M30S) on SPI1: SCK GPIO10, MOSI GPIO11, **MISO GPIO12**, NSS GPIO9, RESET GPIO6, **BUSY GPIO13**, **DIO1 GPIO14**, TXEN GPIO21, **RXEN GPIO22**; DIO3 TCXO 1.8 V, 10 ms; rx-boosted; SPI at 125 kHz; no `rf_pwr_en` hog. Only pins and the TCXO delay differ from the v2 (bold = differs). `embassy-rp` supports the RP2350A and `lora-phy` supports the SX1262, so **the v5e does not force Zephyr** | `boards/proves/proves_flight_control_board_v5e/…_hardware.dtsi` |
| SX126x sync word | Private, `0x1424` (`public_network = false` in `LoRa.cpp`; the native Zephyr driver writes `SX126X_LORA_SYNC_WORD_PRIVATE` to `0x0740`). `lora-phy` takes the sync word as a `u16` in `init_lora` and writes it to the same register, so pass `0x1424` | `LoRa.cpp:27`, `sx126x_regs.h:245`, `lora-phy/src/sx126x/mod.rs` |
| Radio PHY values | 437.4 MHz, BW 125 kHz, SF7 and SF8, CR 4/5, preamble 8, TX power 23 dBm (project `LoRaCfg.hpp`; the library default of 915 MHz and 14 dBm is overridden) | `FprimeZephyrReference/project/config/LoRaCfg.hpp` |
| E22-400M30S band | The v2 module is an SX1268 (the devicetree comment says so; Zephyr has no SX1268 binding and uses the SX1262 one). The 410–493 MHz range is from the Ebyte datasheet as remembered: **confirm against the PDF before the range check is frozen** | `proves_radio_stick_v2_hardware.dtsi` |
| USB serial string | Zephyr builds it from `CONFIG_HWINFO_RPI_PICO_CHIP_ID`: the boot ROM's `DEVICE_ID` and `WAFER_ID` words, 8 bytes, hex. This is **not** the flash unique ID. `embassy-rp` offers `otp::get_chipid()` (OTP rows 0–3, the 64-bit chip ID) and `Flash::blocking_unique_id`. The OTP chip ID is the likely match, since the boot ROM derives those words from it. Byte order and equality are **bench**, in P1: compare against `bench.toml` `usb_serial` | `hwinfo_rpi_pico.c`, `prj.conf:80`, `embassy-rp/src/otp.rs` |
| `lora-phy` DIO3 TCXO | Yes: `TcxoCtrlVoltage` in the config. The wake-up time is a **fixed 10 ms** constant (`BRD_TCXO_WAKEUP_TIME`); the v2 uses 4 ms, so a gap or a fork is needed | `sx126x/mod.rs` |
| `lora-phy` rx-boosted | Yes: `rx_boost: bool` writes `0x96` to the RX gain register | `sx126x/mod.rs` |
| `lora-phy` BUSY wake-up | Partial: `ensure_ready` sends `GetStatus` to wake from sleep, then waits for BUSY low with an async `wait_for_low`. It has no busy-spin and no explicit wake-up delay, so the race behind `zephyr-sx126x-wakeup-busy-delay.patch` is not covered | `sx126x/mod.rs`, `iv.rs` |
| `lora-phy` idle mode | **Gap.** `set_standby` always uses `STDBY_RC`; there is no `STDBY_XOSC` option. The v2 relies on XOSC idle for throughput (`zephyr-sx12xx-xosc-idle.patch`). | `sx126x/mod.rs` |
| `lora-phy` release state | Latest release 3.0.1 (2024-07); `main` is 3.0.2-alpha and active (commits to 2026-12-04). Pin a git revision, not the release | crates.io, GitHub |
| Fastest SPI clock | The SX126x allows 16 MHz. The v2 runs 562.5 kHz after #69. The wiring limit (trace length, series resistors) is not documented in the repo and is **bench** (P2). A faster clock is the main lever in §5.2 | datasheet; `77c9887` |
| GDS time base (Q6) | Cannot be checked yet: `tm-from-stick.bin` and `tc-from-gds.bin` are not recorded. Recording them is the first task of step 4, before `grc-fprime` is written. **bench** | — |
| `headroom_measure` and telemetry (Q7) | It reads the latest value of each channel after a settle delay, so on-change telemetry is enough for `LastRssi`, `LastSnr`, `SendFailures`, queue depth and `CommandsDispatched`. `test_telemetry_rate_and_drops` counts channel updates per second, and on-change sends fewer: it needs a rewrite or a definition change (record in the report) | `test/two-board/headroom_measure.py` |
| `bolero` Kani support (Q15) | Maintained: `bolero` 0.13.7 (2026-10), `bolero-kani` touched 2026-09 | crates.io, GitHub |

<!-- markdownlint-enable MD013 MD060 -->

**Consequence for the plan.** Two `lora-phy` gaps (`STDBY_XOSC` idle and the
TCXO delay) mean the SX126x adapter in `grc-radio` is either a fork or a thin
driver of our own. Decide in P2, where the throughput gap is measured. If the
adapter is our own, `lora-phy` is only a reference for the register sequences.

### 16.2 Answers to the open questions

These are the recommendations in §15 taken as the answers, pending sign-off on
issue 74. Where a question needs a bench run, the check is named.

<!-- markdownlint-disable MD013 MD060 -->

| Q | Answer | Check |
| --- | --- | --- |
| Q1 | Small hand-written FPP model of the subset; F Prime tooling builds the dictionary JSON; `build.rs` generates the Rust enums from it | Step 4: IDs and names equal today's |
| Q4 | The pool fails visibly first (`NoBufferAvailable` on the 18th frame), then the task stops reading the endpoint (USB NAK). It retries when a buffer frees | Step 5: `test_link_recovers_after_frame_buffer_exhaustion` |
| Q12 | A pinned nightly for Miri and `cargo-fuzz` only; the firmware builds on stable | Step 2 CI |
| Q13 | Host simulation tests first; a Quint model only if they find an ordering bug | — |
| Q14 | Kani gets 5 minutes in total per PR; larger bounds run nightly. Revisit after the first CI run | Step 2 CI |
| Q15 | Separate `proptest`, `cargo-fuzz` and Kani harnesses. `bolero` is maintained, so it stays the fallback if the duplication proves large | — |

<!-- markdownlint-enable MD013 MD060 -->
