# Spike progress (#74)

Where each step of `implementation-plan.md` stands, what was checked and how,
and what is waiting on the bench. Updated as work lands; the numbers for the
report are in `spike-report.md`.

**State of the bench:** the Pi at `factory-2` asked for a Tailscale re-check
partway through step 3, and no run on the sticks was possible after that. Every
exit criterion that needs a stick is therefore **not yet checked**, and is
listed below as pending. Everything that runs on the host is checked.

## Step status

<!-- markdownlint-disable MD013 MD060 -->

| Step | Host-side work | On the bench |
| --- | --- | --- |
| 0. Before any code | Done, see `architecture.md` section 16 | Baselines pass on `main` (done) |
| 1. Prototypes | Done: `step1-findings.md` | P1 and P2 ran on the v2 (done) |
| 2. Workspace and tooling | Done; `nix flake check` passes on aarch64-darwin | Linux CI not run yet (nothing pushed) |
| 3. Board bring-up | Code written, clippy clean, image builds (86 KB flash) | **Pending**: version over RTT, panic and stack overflow reset, ports found by serial, `make flash1` of the Rust image |
| 4. Control port core | Done: CRC, space packets, TM frames, commands, events, telemetry, dispatcher, 10 ms flush; the GDS's own decoders accept the packet layouts | **Pending**: conftest boot check, `test_command_round_trip_is_fast`, `test_downlinks_telemetry` |
| 5. Data relay | Done: detector, frame pool, radio state machine, link framing, `Radio` trait, SX126x driver, fake | **Pending**: the data-link tests with the v3 as peer |
| 6. Frequency change | Done: range check, reply ceiling, new one-board test written | **Pending** |
| 7. Bootloader | Done: state machine, key derivation, reset ordering in `control_port.rs` | **Pending** |
| 8. Full suite and rate | Nothing to do on the host | **Pending** |
| 9. Measurements | `criterion` benches run; stack scan and session test updated | **Pending**: cycle counts (`bench-cycles`), stack headroom, `tracing` cost |
| 10. Report | `spike-report.md` partly filled (size) | **Pending** |

<!-- markdownlint-enable MD013 MD060 -->

## What is verified on the host

- `cargo test`: 119 tests across the crates, all passing. `cargo clippy`
  with `-Dwarnings` passes on every crate, including the lints that forbid
  `unwrap`, indexing and unchecked arithmetic in the portable crates.
- `cargo-mutants` on the four portable and driver crates: 325 mutants, 241
  caught, 37 unviable, 6 timed out (infinite loops, which is a catch), **41
  missed**. The first run missed 81; the tests added since close the rest of the
  real gaps. What remains is equivalent or not observable on the host: `|` against
  `^` on bits that never overlap (frame headers, IRQ masks), the fake radio's own
  bookkeeping, the pin and BUSY helpers (the mock pins never fail), and the match
  arm for `State::Failed` that the catch-all arm repeats. Surviving mutants are
  explained here, not hidden.
- The recorded GDS session decodes: all 9 TC frames in `tc-from-gds.bin` are
  found by the detector, and the commands decode (seven `CMD_NO_OP`, the
  dropped `CMD_NO_OP_STRING` as an invalid opcode, and `SET_FREQ`).
- The F Prime event and telemetry packets the port builds decode in the real
  GDS decoders (`fprime_gds`) with the right names, severities and arguments.
- The SX126x driver sends the byte sequence `lora-phy` sent on the v2 in step
  1, pinned by tests (frequency word, PA config, TCXO, sync word).

## Where the port differs from the design

Each is a decision made while writing the code. Say if one should go back.

1. **The dictionary is a trimmed copy of today's, not an FPP model** (Q1).
   `scripts/trim-dictionary.py` keeps the 4 commands, 15 events and 7 channels
   with their exact ids and names, and the result is the GDS's dictionary too.
   Less tooling than an FPP model, and the same single source. The cost is that
   the trim must be re-run when the full dictionary changes.
2. **A thin SX126x driver, not `lora-phy`** (architecture section 16). Step 1
   showed `lora-phy` cannot idle in `STDBY_XOSC` and its `rx()` cannot be
   cancelled safely. The driver is about 400 lines with tests.
3. **`tracing` needs an allocator.** `tracing-core` 0.1 boxes its subscriber in
   an `Arc`, even without `std`. The board installs a 512-byte bump allocator
   that serves that one allocation at boot and never frees. Nothing else
   allocates; a later request fails and resets the stick. This is a finding for
   the report: the "no allocation" rule holds except for this one.
4. **The stack limit is set in `main`, not before RAM init.** `embassy-rp`
   already owns cortex-m-rt's `__pre_init` hook, so `MSPLIM` is written first
   thing in `main`.
5. **TM frames carry no idle packet.** The GDS discards the 0x44 fill byte by
   byte (it is not a version 0 header), as it does today, so a frame is its
   packets, fill and CRC.
6. **Uplink buffer accounting.** A frame holds its pool buffer until its send
   finishes, so the 17 buffers are 16 queued and one in flight, as the tests
   expect.
7. **Spreading factor is a build setting** (`GRC_SF=7` or `8`), per ADR 0007.
   The bench's v3 and the CI images run SF8, so bench runs need `GRC_SF=8`.

## Needed from you

Re-authenticate the Tailscale SSH check for `ngay@factory-2` (the link in the
last SSH error). With the bench back, the order is: flash the fault-test images
(step 3), the plain image (steps 3 and 4), then `make bft1`.
