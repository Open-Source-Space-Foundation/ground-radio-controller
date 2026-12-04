# Iteration 005 — TCXO startup delay 4 ms

- **Date (UTC):** 2026-12-04T05:10:00Z
- **Track:** `link-throughput`
- **Verdict:** **KEPT**
- **Commit:** `c0bd446` + device-tree change | boards: v3 and v2

## What We Tried

Iteration 002 swept `tcxo-power-startup-delay-ms` and rejected 4 ms only
because +2.8% missed the old fixed 3.5% bar. Under `research/stats.py` it
qualifies, and 4 ms keeps 4x margin over 1 ms, where one run corrupted a
frame. Re-measured on top of iteration 004 (the XOSC idle patch), which
already removed one TCXO wait. The edit is `10` to `4` in the v3 device tree
and the v2 hardware dtsi; the v5e board is untouched.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 580.50 | 598.00 | +3.01% | ±0.4 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 578.75 | 594.90 | +2.79% | ±0.7 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

95% interval of the median difference: [+16.8, +18.1] and [+15.8, +16.7] B/s.
First pass (598.0 / 595.45) and the fresh-flash confirmation agree. `test1`,
`test2` (12 main plus 3 long) and `test2-linux` pass on both NEAR choices.

## Takeaways & Next Idea

- The gain on top of 004 is larger than one shortened wait predicts, so the
  XOSC idle did not remove every TCXO restart. The wait that remains is worth
  finding.
- A TCXO delay is a hardware timing. 4 ms is 4x the failing 1 ms, but it was
  tested on one pair of sticks at bench temperature only. Re-check at the
  temperature extremes before flight use.
- Next: find the remaining TCXO restart in the RX re-arm.
