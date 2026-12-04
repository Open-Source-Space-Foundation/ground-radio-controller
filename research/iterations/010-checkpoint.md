# Iteration 010 — Checkpoint

- **Date (UTC):** 2026-12-04T12:30:00Z
- **Track:** `link-throughput`
- **Verdict:** **CHECKPOINT**
- **Commit:** `bcff426` | boards: both

## What We Tried

Four kept changes (001, 004, 005, 007) are on the branch. After `make recover`
and a fresh flash of both sticks, ran `test1`, `test2` (12 main plus 3 long)
and `test2-linux` with each stick as near, then 10 fresh measurement runs.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Original baseline | Now | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 540.65 | 607.10 | +12.29% | ±0.6 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 538.25 | 604.45 | +12.30% | ±0.5 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

`test1` 8 passed, `test2` 15 passed, `test2-linux` 1 passed, for both NEAR
choices. An earlier checkpoint attempt was discarded: `make flash2` failed at
its start and every result after it came from an unwell bench.

## Takeaways & Next Idea

- 96.6% of the 628.6 B/s air-time ceiling; about 14 ms a frame remains.
- Open: the v3 receiver drops a packet that follows another within 1 ms, and
  the idle current with the TCXO kept on is unmeasured.
