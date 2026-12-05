# Iteration 016 — Pace The Long Streams By Delivery

- **Date (UTC):** 2026-12-05T22:30:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `b563036` | boards: both (tests only)

## What We Tried

The long suite's two stream tests wrote a frame and slept 1.0 s, a pace written
for SF8; a frame cycles in about 0.7 s on this link, and iteration 009 showed a
shorter fixed sleep loses frames to the read limit. Now each stream writes frame
i and reads frame i-1 (`_stream` in `test/two-board/long_test.py`): delivery sets
the pace, and never more than two frames are queued, at any link speed. It
still sends 64 max-size frames each way and checks every byte, in order.

The difference from before: the old stream kept at most one frame in flight
and idled between frames; the new one keeps two in flight and does not idle,
so it is the slightly harder test. The ping-pong test is unchanged.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_long_stream_s` | 64.1 | 45.6 | -28.86% | ±0.1 | 20 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Before: 64.1 s a stream in 3 of 3 rounds on the same bench and images. After:
45.5 to 45.7 s in 20 of 20 rounds (ten with each stick as near), all passing
with no lost frame. That saves about 18.5 s a stream, about 37 s a bench job
and about 74 s on a main run, which the pull request run cannot show: the long
suite runs only on pushes to main. One round took 181 s in total with both
streams at 45.6 s; the extra 87 s was a fixture recovering a probe fault.

## Takeaways & Next Idea

- The main run is about 74 s shorter by this measure; confirm it on the first
  main run after the merge.
