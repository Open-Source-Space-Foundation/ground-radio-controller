# Spike progress (#74)

Where each step of `implementation-plan.md` stands, what was checked and how,
and what is waiting on the bench. Updated as work lands; the numbers for the
report are in `spike-report.md`.

**State of the bench:** reachable again. Steps 3 to 9 have been run on the v2
with the v3 as peer; the numbers are below and in `spike-report.md`. The v3
port also passes on the bench (`spike-report.md`, section 11). Not yet
done: most Kani proofs (#79) and a CI run (nothing is pushed). Fuzzing, Miri,
`no-panic` and the state machine proofs ran on 2026-12-06 (see
`spike-report.md`).

## Step status

<!-- markdownlint-disable MD013 MD060 -->

| Step | Result |
| --- | --- |
| 0. Before any code | Done, see `architecture.md` section 16 |
| 1. Prototypes | Done: `step1-findings.md` |
| 2. Workspace and tooling | Done; `nix flake check` passes on aarch64-darwin. CI not run (nothing pushed) |
| 3. Board bring-up | **Passes on the bench**: version and a typed `tracing` event over RTT; both ports found by serial; a forced panic and a forced stack overflow each reset the chip and the host sees it re-enumerate; `make flash1` flashes the Rust image |
| 4. Control port core | **Passes**: `test1` (17 tests) including `test_command_round_trip_is_fast` and `test_downlinks_telemetry` |
| 5. Data relay | **Passes**: `test2-main` 12 of 12 with the v3 as peer, zero reboots |
| 6. Frequency change | **Passes**: both frequency tests, and the new out-of-range `SET_FREQ` test |
| 7. Bootloader | **Passes**: the bootloader tests in `test1`, including the reboot into BOOTSEL |
| 8. Full suite and rate | **Passes**: `test2` 15 of 15 (the 3 long tests included), USB suspend test passes. Rate: SF7 613.2 and 607.4 B/s against Zephyr's 604.2 and 607.1; SF8 350.9 and 348.8 against 348.3 and 348.7 |
| 9. Measurements | Cycle counts, stack headroom, flash and RAM, `tracing` cost and mutation results are in the report. Not done: the `bench-cycles` TX-to-TX gap, and `cargo-mutants` on the radio task beyond the state machine |
| 10. Report | `spike-report.md` filled except the decision |

<!-- markdownlint-enable MD013 MD060 -->

## Found on the bench

1. **`SYSRESETREQ` does not re-enumerate USB on the RP2350.** It resets the
   cores and leaves the USB pull-up on, so the host never sees the stick go. A
   fault now triggers the watchdog, which resets the whole chip.
2. **A stack overflow locks the core up** if the fault handler pushes onto the
   overflowed stack. The hard fault entry is assembly: it clears `MSPLIM`,
   moves SP to the top of the stack and only then calls Rust.
3. **The GDS needs an idle packet, not 0x44 fill.** Its reassembler reads
   the bytes after the last packet as a packet header. Frames end in an idle
   space packet (APID 0x7FF), as the Zephyr stick's do, and packets that would
   leave a 1 to 6 byte gap are refused.
4. **Telemetry is sent on change, grouped at the 10 ms flush** (architecture
   section 4.2). A first attempt sent it at most once a second, because
   `test_downlinks_telemetry` waited for a channel after the command's events.
   The channel can now ride in the same frame, so the test starts its search
   before it sends the command (`send_and_assert_telemetry`). `test1` and
   `test2-main` pass.
5. **A frame with no free buffer is dropped**, as Zephyr does. The Q4 idea of
   stopping the USB read and retrying breaks
   `test_link_recovers_after_frame_buffer_exhaustion`.
6. **The bench's v3 was on SF7 after my comparison run**, which made every link
   test fail until I flashed the CI image back. Not a port bug, but a trap: the
   spreading factor of both sticks must match.

## What is verified on the host

- `cargo test`: 120 tests across the crates, all passing. `cargo clippy`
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

1. **The dictionary is generated from a small FPP model** (Q1). It first
   came from a script that trimmed the F Prime image's dictionary to the 4
   commands, 16 events and 7 channels the stick keeps. `dictionary/` now holds
   stand-in components with the same ids and names, and `fpp-to-dict` writes
   `dictionary.json` from them, with no F Prime tree. The GDS reads the same
   file.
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
5. **TM frames end in an idle space packet**, as the Zephyr stick's do (found
   on the bench, see above).
6. **Uplink buffer accounting.** A frame holds its pool buffer until its send
   finishes, so the 17 buffers are 16 queued and one in flight, as the tests
   expect.
7. **Spreading factor is a build setting** (`GRC_SF=7` or `8`), per ADR 0007,
   with the flake packages `firmware-v2` (SF7) and `firmware-v2-sf8`. The CI
   images and the bench's v3 run SF8; the local builds run SF7.
8. **A frame with no free buffer is dropped.** This differs from the
   architecture (Q4) and matches today's firmware, which the tests pin.
