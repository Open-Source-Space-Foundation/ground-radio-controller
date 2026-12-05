# Iteration 015 — Wait For The Burst To Land, Not A Clock

- **Date (UTC):** 2026-12-05T22:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `0ab648b` | boards: both (tests only)

## What We Tried

This is the second attempt at iteration 009, which paced the paced tests at
0.5 s and lost frames. Its cause, from another agent's analysis and confirmed
here: a paced frame cycles in about 0.7 s, so a host paced faster builds a
backlog, and the data ports' 2 s read limit covers a whole `read_until` call.
Frames were late, not lost: at 0.5 s pace with a 2 s read limit both drain tests
failed in 2 of 2 rounds, and with a 20 s limit they passed in 2 of 2.

`test_link_recovers_after_frame_buffer_exhaustion` no longer sleeps 17 s. After
the 18-frame burst it reads the 17 frames the stick relays (the drain limit is
raised for that read only), then sends the fresh frame and requires it to be
the very next frame.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_exhaustion_test_s` | 19.1 | 14.2 | -25.65% | ±0.1 | 20 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Twenty rounds on the bench against the images of the run under test, ten with
each stick as near: all passed, in 14.1 to 14.5 s. An 18-frame burst delivered
exactly 17 frames in 3 of 3 runs, one every 0.71 s (about 12 s to drain).
Cutting the drain to 16 frames on purpose made the test fail (the 17th burst
frame arrives where the fresh frame should), so the new wait can fail. The test
is also stricter than before: it asserts that 17 frames arrive and that the
fresh frame follows them, where it used to accept any frame ending the read.

## Takeaways & Next Idea

- The saving is about 5 s a job, less than first estimated, because a burst
  drains at 0.71 s a frame, not 0.41 s. It no longer depends on a pace constant.
- `test_link_recovers_after_unread_data_port` still sleeps (10 s): its port is
  closed, so the host cannot see frames land. It needs a firmware-side
  observable and is left alone.
