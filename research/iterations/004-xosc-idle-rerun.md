# Iteration 004 — Idle in STDBY_XOSC (re-run of 003)

- **Date (UTC):** 2026-12-04T03:50:00Z
- **Track:** `link-throughput`
- **Verdict:** **KEPT**
- **Commit:** `c48d5fe` + patch | boards: both (shared driver)

## What We Tried

Iteration 003 was reverted only because +2.4% missed the old fixed 3.5% bar.
Under `research/stats.py` (interval above zero and gain above 1%) it qualifies.
Same change as 003, now shipped as `patches/zephyr-sx12xx-xosc-idle.patch`:
idle in `STDBY_XOSC` instead of sleeping, and set the TX/RX fallback mode to
`STDBY_XOSC`.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 566.85 | 580.50 | +2.41% | ±1.3 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 563.70 | 578.75 | +2.67% | ±0.4 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

95% bootstrap interval of the median difference: [+13.0, +14.4] and
[+14.8, +15.5] B/s. First pass (580.4 / 578.65) and the fresh-flash
confirmation agree. `test1`, `test2` (12 main plus 3 long) and `test2-linux`
pass on both NEAR choices.

## Takeaways & Next Idea

- One of the two TCXO waits is gone; one 10.9 ms wait remains in the RX
  re-arm. Finding it is worth about another 2.5%.
- The TCXO stays powered while idle, so idle current rises. Measure it before
  any battery-powered use.
- Next: re-evaluate the 4 ms TCXO delay (iteration 002) on top of this.
