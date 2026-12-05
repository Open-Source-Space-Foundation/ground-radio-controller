# Future ideas

Status is `proposed`, `kept (iter NNN)` or `reverted (iter NNN)`.

## link-throughput

- **SX126x BUSY spin** — kept (iter 001). +4.8% both directions.
- **Skip the RX re-arm between queued sends** — proposed. After iter 001 the RX
  `lora_config` plus `Rx()` still costs 16 ms per frame and the TX config 7 ms.
  Re-arming only when the uplink queue is empty would save up to 16 ms (about
  3.6%). Must keep receive working for the peer and stay safe if a send fails.
- **Find the remaining config cost** — proposed. 23 ms per frame is still
  config; count SPI commands and BUSY time per `lora_config` to see if the
  mode changes (standby, packet type) can be skipped when unchanged.
- **Send overhead beyond air time** — proposed. `lora_send` takes 413.5 ms
  against a computed 395 ms air time: look at TX-start and TX-done latency.
- **SPI clock above 562.5 kHz** — reverted earlier (PR #69): frames lost at
  750 kHz and up. Do not repeat unless the cause of the loss changes.
- **TCXO startup delay** — 4 ms kept (iter 005). 2 ms was +3.7% over the
  old best, but 1 ms corrupted a frame; 2 or 3 ms needs a human decision.
- **Stay in STDBY_XOSC** — kept (iter 004; first reverted in iter 003 under
  the old 3.5% bar). +2.4% / +2.7%. One 10.9 ms TCXO wait remains in the RX
  re-arm: find the command that drops the chip to STDBY_RC.
- **Skip the TX reconfig between queued sends** — reverted (iter 008): +1.4%
  but a packet is lost at the v3 receiver when the gap falls under about 1 ms.
  Retried with a minimum gap (iter 009): 2 ms is at the floor (+1.0%) and
  only 2x above the failing gap; 4 ms gives under 1%. Needs the receiver's
  limit understood first.

## fault-recovery

- **Corrupted bytes delivered at a too-short TCXO delay** — proposed.
  With `tcxo-power-startup-delay-ms = <1>` one of 20 runs (two to one) delivered
  a frame whose bytes differed from what was sent. Check why a corrupt packet
  passed the LoRa CRC and reached the host, since a bad packet should be dropped.
- **v3 receiver drops a packet that follows another by under about 1 ms** —
  proposed. Reproduced in iteration 008 with the v2 sending two small frames
  back to back and no TX reconfiguration between them
  (`test_link_one_to_two_back_to_back_packets`, NEAR=v2, fails every run).
  Read the receive path to see whether the RX restart after RxDone is slow.

## ci-speed

- **Start `hil` after its own build** — proposed. Both `hil` jobs wait for all
  four builds; v1 and v5e finish about 50 s after v3. Expected gain: 40 to 50 s
  on every run.
- **Cache the workspace setup** — kept (iter 001). Build phase -22%.
  Original note: `nix run .#setup` takes 2 min 10 s in
  each of four parallel jobs (submodules plus west update). Cache keyed on the
  submodule SHAs and `west.yml`.
- **Run the long suite for one board only, or concurrently with the other job's
  build** — proposed. Main spends 7 min on the long suite in two jobs.
- **Rewrite the tests in Rust (issue 74)** — not pursued. Measured test time is
  air time and flashing; the Python host is not the bottleneck. Revisit with
  the spike.
- **Flash both sticks at once** — do not repeat: it timed out on the shared hub
  (see the `flash2` comment in the Makefile).
- **Build-only dev shell** — reverted (iter 007). A smaller closure (the
  build job fetched 266 store paths, 1 GiB) gave no gain: 179 s against 168 s.
- **Fetch the peer images beside the builds** — reverted (iter 003). Bench phase
  -28 s but the wall-time interval crosses zero. Retry only bundled with a
  change that makes the bench phase's spread smaller.
- **Evaluate the dev shell once per bench job** — kept (iter 004).
  `nix develop -c` costs 9.7 s on the runner; wall time 725 s to 574 s.
- **Skip build and bench on docs-only PRs** — kept (iter 006). 52 s instead of
  a full run; pushes to main still build.
- **Cheaper per-test reset** — proposed. One-board tests take 3 to 4 s each,
  mostly the stick reset and GDS start before every test. A longer-lived
  fixture would save about 20 s per job but weakens test isolation.
- **Cancelling a run during `Flash` can wedge both probes** — proposed (seen
  during the ci-speed track). After a PR run was superseded mid-flash, the next
  job failed with "Failed to open the debug probe"; `make recover` found both
  probes not answering and a USB controller reset fixed it. The job's own
  `Recover the bench's USB` step passed just before, so the check missed it.
  Look at making `Recover` fail on a probe that answers a read but cannot be
  opened for download.
- **Flash at a 4 MHz SWD clock** — reverted twice (iter 008, iter 014: 3 of
  10 jobs had a mid-suite probe fault, against 1 in 30 at the default clock).
  First note: 51 s to 31.5 s per bench
  job, but 1 of 8 flash pairs failed to open the second probe and needed
  `make recover`; a 12-pair stress test did not reproduce it. Retry at 2000 kHz
  (17 s per stick) only with a way to tell the probe-open fault from the clock,
  for example after the open-failure fault below is understood.
- **Reset both sticks in parallel before a two-board test** — examined, not
  pursued. `probe-rs reset` takes about 1.1 s per stick; two at once took 0.3
  to 2.3 s, so at best 1 s per test (about 15 s per job) with an outlier on the
  shared hub. Not worth the contention risk.
- **Drop `git clean` from the unpatch step** — examined, not pursued. No patch
  adds a file today, so it is a 6 s step that could go, but a future patch
  that adds a file would then fail the cached run.
- **Run the long suite for one NEAR choice only** — proposed, needs a decision.
  Main spends about 7 min on it across both bench jobs, the largest main-only
  cost. It would halve that and halve the coverage the program asks for.
- **Second probe fails to open right after the first flash** — retry kept
  (iter 013): a recover and one more flash. Original note: Seen
  once at 4 MHz (iter 008) and once after a cancelled run: `Failed to open the
  debug probe: Could not determine a suitable packet size`, both probes then
  not answering, fixed by a USB controller reset. Not reproduced in 12 flash
  pairs on the idle bench. Try a short retry in `bench.flash` (re-open once
  after a wait) or `make recover` between the two flashes, with a regression
  test for the retry.
- **Pace the tests at the SF7 airtime** — reverted (iter 009), redone as
  delivery waits (iter 015 exhaustion test, iter 016 long streams: about 5 s
  and 37 s a job). Cause: late frames past a 2 s read limit, not lost frames.
  First note: 0.5 s pacing
  loses frames on current images: paced frames cycle in about 0.62 s, not
  0.41 s. A margin of 0.8 s saves only about 5 s a job.
- **Paced single frames take about 0.62 s, back-to-back frames 0.41 s** — proposed
  (link-throughput). Found in iter 009: below 0.62 s of pacing the stick loses
  frames. The extra 0.2 s a frame when the link has idle gaps is the TX
  reconfiguration and RX re-arm the back-to-back path skips; a single send after
  an idle period could skip them too.

## ci-speed: ideas from another agent's analysis

Numbers are that agent's, not re-measured here, and were taken before
iteration 009 was reverted (its 0.5 s pacing figures no longer apply). Ideas
that would lose coverage are left out on purpose: dropping a test, shorter
long-suite streams or ping-pong, running the long suite for one board or
nightly, and changing what the exhaustion test sends.

- **Each `hil` job waits only for its own board's build** — not pursued. On 28
  recent cached runs the last build ended 0 s after the v2 and v3 builds in 22
  of them (6 to 21 s in the rest), so the saving is now near zero. Original
  note: split the build matrix so v2 and v3 are one job and v1 and v5e
  another, keeping the check names. The last build finished 10 to 56 s
  (median 22) after the stick builds in 8 runs. `release` still needs every
  build; `hil` would run even if v1 or v5e failed. Measure `hil` start minus
  its build's end.
- **Shorter boot NO_OP wait** — kept (iter 010). About 5 s a job, not 13 s a
  run. Original note: `NO_OP_TIMEOUT_S` 2.0 to about 0.5 in
  `test/conftest.py`, keeping the 10 s deadline. 7 to 11 NO_OPs a run wait out
  the full 2 s, all in the one-board suite; about 13 s saved. NO_OP is safe to
  send twice. Cause (a lost command before the GDS reopens its port) is inferred.
- **Keep the Python bytecode cache between jobs** — kept (iter 011). One-board
  step 26 s to 21 s. Original note: The venv is
  rebuilt every job, so the first suite spends about 4.7 s compiling bytecode
  (9.2 s start-up against 4.5 s for later suites). Untested: that the cache
  stays valid with uv's install mode.
- **Start pytest while the GDS binds** — examined, not pursued. `run_tests` in
  `test/bench.py` starts the GDS, polls until both sockets are bound, then
  starts pytest. Overlapping them saves at most the bind wait, about 2 s a
  suite (about 6 s a job), and needs the harness to watch the GDS while pytest
  runs and kill it if the GDS exits early. About 1% of a run for new process
  orchestration: below what a run can show. Original note: about 2.2 of the
  4.5 s start-up is waiting for the bind; 6 to 12 s a run. Unchecked that the
  test API tolerates an early connect; a GDS that never starts would show as
  test timeouts, not a clear error.
- **Small fixes** — mostly closed. `POLL_S` 0.2 to 0.02 in `wait_for_ports`
  was tried and reverted (iter 012): no step-level change. The 1 s sleep in
  `test_accepts_valid_tc_frames` and the full 2 s read timeout in
  `test_link_breaks_after_mismatched_freq` are negative checks, so
  shortening them narrows what they catch: not pursued.
- **Flash stick two while stick one runs the one-board suite** — proposed, high
  risk. About 50 s a run, since the one-board suite never touches stick two.
  The same shared-hub contention that timed out parallel flashing. Stress it
  on the idle bench (20 or more cycles) before CI, and not before the hub
  change below.
- **Fit the multi-TT powered hub that `test/README.md` recommends** — proposed,
  hardware. About 6 s directly, and it is what makes the two ideas above and
  parallel flashing safe. The bench baseline would need capturing again.
- **Recover found a wedged probe in 9 of 16 jobs, at the default clock too** —
  observation (unverified here). The only run with no controller reset was the
  4 MHz one. It weakens the case that the clock caused iteration 008's
  failure; it does not clear it. Revisit 2000 kHz after the probe-open retry
  exists, and measure resets per job.
- **A one-off 75 s stall before `test_command_round_trip_is_fast`** — observation.
  Seen once in the v3 job of main run 47279794871; the junit file has no output
  to explain it.
- **`probe-rs download --preverify`** — examined, not pursued. Bench timings: a
  byte-identical image 8.8 s (v3) and 8.6 s (v2) against 23.6 s and 25.2 s for
  a full flash, but a near-identical image costs 32.4 s and 33.3 s, since it
  verifies and then reflashes everything, not just the differing pages. Two
  builds of the same sources differ by 7 bytes (an embedded git version
  string, e.g. `413c454-dirty`), so an identical image never happens. It would
  only pay off with reproducible builds and a page-level diff flash.
- **The probe-open fault also appears on an idle bench** — observation. With CI
  idle and only my `probe-rs download` calls running, the first calls of one
  session failed with `Failed to open the debug probe`, a second session failed
  every call, and recovery needed a USB power cycle, not just a controller
  reset. So the fault does not need CI contention or a cancelled flash. It
  raises the value of an automatic recover-and-retry in `bench.flash`.
- **Is the bench host memory, disk or CPU bound?** — measured (no change
  proposed). The runner is a Pi 4 (four Cortex-A72 at 1.8 GHz, 8 GB, an SD card,
  no pressure counters), sampled with `vmstat` on the idle bench: dev-shell
  start 9.8 s, venv rebuild 10.9 s, pytest start-up 17 s (with a 9.7 s dev
  shell), one-board suite 38 s. In the start-up phases CPU was 26 to 28% busy
  on four cores (one core at 100%) with 0% iowait, 0 MB read (page cache) and
  at most 23 MB written; the lowest available memory was 6.9 GB of 8 GB (about
  1.1 GB in use) and no swap moved. In the one-board suite CPU was 15% busy and
  82% idle. So: single-thread CPU bound while starting things, hardware-wait
  bound while testing, not memory or disk bound. A 1 GB board has no headroom;
  an NVMe disk would show nothing here. A faster core (Pi 5: A76 at 2.4 GHz)
  could roughly halve the start-up phases, about 25 s a job; a Pi 5's separate
  USB controllers might also avoid the shared-hub contention (untested).
- **A stall of about 70 s inside the one-board tests** — observation. Seen in
  the v2 job of the iteration 013 run (86 s for 11 tests against about 20 s)
  and, per another agent, once in the v3 job of main run 47279794871. Not the
  flash and not the new unit tests; cause unknown. Capture pytest's
  `--durations` and the GDS log the next time it appears.
- **A mid-suite probe fault can leave the GDS unable to reach stick one** —
  proposed. From an RCA of run 47441388381, attempt 1 (v2 job, commit 630e00b,
  4 MHz): five two-board tests passed, then stick one's USB serial device
  vanished and the GDS's deframing thread died (`OSError: [Errno 5]` on port
  open). The next reset could not open a probe, `bench.recover` reset the USB
  controller and reported everything back, yet stick one answered no NO_OP
  after two resets and the other five tests failed. The same commit passed on
  attempt 3. Not explained: why stick one stayed unreachable. Candidates, none
  tested: the GDS never reopens the port after its thread dies; the stick did
  not boot; the port did not come back. The logs were lost (a later attempt
  overwrote the artifact; fixed in the next push with one artifact per attempt
  and the host's `dmesg`). The packet-size fault itself is not new or caused
  by the clock: it appears in iteration 009's run too, between suites, where
  `make recover` fixed it and the tests went on (that run's failed tests were
  the 0.5 s pacing assertions, not this fault). Next: run the two-board suite
  20 or more times on the idle bench and see whether a failure after the USB
  reset always loses stick one; restart the GDS when its reader thread has
  died after a recover; a stub-probe test for that path.
- **Stop and rerun against a new GDS when stick one is lost** — in place
  (d996d82), unproven against the real fault. Unit tests with stubs pass, and
  a USB controller reset 12, 28 and 45 s into the two-board suite on the idle
  bench lost no stick: only the interrupted test failed and the rest passed,
  so the GDS-lost state did not occur. The RCA's fault seems to need a timing
  race (the GDS reopening the port while the device is half there). Capture
  the next real occurrence with the per-attempt logs and the kernel log, and
  check that the rerun starts and passes.
