# Iteration 012 — Poll For A Stick's Ports Every 20 ms

- **Date (UTC):** 2026-12-05T14:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **REVERTED (noise)**
- **Commit:** `ce389a9` | boards: both (tests only)

## What We Tried

`wait_for_ports` checked every 0.2 s, which adds about 0.1 s on average to each
wait after a reset. On Linux a check is two path lookups, so it now polled
every 0.02 s (`PORT_POLL_S`). The idea came from another agent's analysis.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_one_board_s` | 21.0 | 22.5 | +7.14% | ±1.0 | 6 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Six jobs: the one-board step took 21 to 23 s (before: 20 to 22 s) and the
two-board step 70 to 72 s (before: 70 to 72 s). Wall time (534 to 560 s) looked
lower than the previous 561 to 613 s, but the steps did not move, so that is
noise. All runs passed.

## Takeaways & Next Idea

- The ports are already up when most waits start (the reset waits for the
  stick to leave USB first), so the polling period is not a cost.
- The one-board step is now about 21 s, of which about 10 s is pytest start-up
  and the GDS (see the ideas file); the rest is the tests and resets.
