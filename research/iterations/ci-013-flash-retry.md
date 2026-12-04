# Iteration 013 — Recover And Flash Again When A Probe Will Not Open

- **Date (UTC):** 2026-12-05T16:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `b5247c3` | boards: both (bench harness)

## What We Tried

A probe that cannot be opened (`Failed to open the debug probe`, `Could not
determine a suitable packet size`) failed a bench job and wedged both probes. It
happened after a cancelled run, at a 4 MHz flash clock, and on an idle bench with
only manual probe-rs calls, and each time `make recover` fixed it.
`flash_recovering` in `test/bench.py` (used by `make flash`) now flashes, and on
failure checks the bench with `faults()`; if a probe does not answer it runs
`recover` and flashes once more. A failure with a healthy bench, or a second
failure, is raised. `recover` calls plain `flash`, so there is no recursion.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_flash_s` | 51.5 | 51.0 | -0.97% | ±0.5 | 6 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Three stub-probe tests (`test/unit/flash_recovery_test.py`, run by
`make test1`) cover it: a probe that cannot be opened is recovered and flashed
again (two downloads, one recover); a failure with a healthy bench is not
retried; and a recover that does not help fails after exactly two downloads.
With the retry removed the first and third fail. The retry did not fire in the
three CI runs (flash 50 to 52 s, all passed), so this shows the change is free
when the bench is well, not that it recovers a real fault yet.

One run had a stall unrelated to the change: the one-board step of the v2 job
took 92 s against about 21 s, pytest itself reporting 86 s for 11 tests, with
a gap of about 70 s inside the one-board tests. Another agent saw a 75 s stall
in the v3 job of a main run. The cause is not known.

## Takeaways & Next Idea

- Next: retry the 4 MHz flash clock with the retry in place, and count how
  often the retry fires over many flashes.
