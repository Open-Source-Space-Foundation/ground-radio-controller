# Iteration 009 — Pace The Paced Tests At The SF7 Airtime

- **Date (UTC):** 2026-12-05T08:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **REVERTED (guardrail)**
- **Commit:** `8fba566` | boards: both (tests only)

## What We Tried

`MAX_FRAME_AIRTIME_S` in `test/common.py` was 1.0, written when the link was
SF8. The link is SF7: a max-size frame is about 395 ms on air and a frame
cycle takes about 0.41 s (iteration 000 and the throughput work). Tests that
sleep in frame units therefore waited twice the needed time: the buffer
exhaustion test (17 frames), the unread data port test (10 frames) and the long
suite (128 frames, with a literal `1.0`). The constant is now 0.5 s, still above
the frame cycle, and the long suite uses it.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_two_board_s` | 64.0 | 43.7 | -31.72% | ±0.2 | 3 | 0 | 0 |
| `ci_long_s` | 209 | 102 | -51.20% | ±0.3 | 3 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Both are on the bench, three rounds of `make test2-main` and `make test2-long`
on the measurement checkout: 12 passed in 43.5 to 43.9 s, and 3 passed in
96 s (102 s with start-up). Before, from the junit reports and the last main run's
step time: 64 s and 209 s. The long suite runs only on pushes to main, so CI
cannot exercise it on a pull request; the bench run is the evidence, with older
images than main's. No frame was lost in any round.

## Outcome: reverted

CI failed the change in all three attempts, on both boards: the two tests that
sleep to let a queue drain (`test_link_recovers_after_unread_data_port` and
`test_link_recovers_after_frame_buffer_exhaustion`) lost their last frame. The
bench rounds above had passed because the bench checkout held older images.
Rerun on the bench with that CI run's own images, by pace:

<!-- markdownlint-disable MD013 MD060 -->

| Pace (s) | Two drain tests | Long suite |
|---|---|---|
| 0.5 | both fail | 2 of 3 fail |
| 0.55 | both fail | not run |
| 0.6 | one fails (both rounds) | 2 of 3 fail |
| 0.65 | both pass (both rounds) | not run |
| 0.7, 1.0 | both pass | 1.0 was the original |

<!-- markdownlint-enable MD013 MD060 -->

A send cycle with idle gaps between frames takes about 0.62 s on these images,
not the 0.41 s of a back-to-back stream, so a host paced faster than that
overruns the stick and loses frames. A pace with real margin (0.8 or more)
saves about 5 s a job, which is not worth a flaky test.

## Takeaways & Next Idea

- The 1.0 s constant was right for paced sends; only its comment (SF8) was stale.
- A mistake: the first bench validation used older images than CI, so it passed
  while CI failed. Validate on the images of the run under test.
- Paced single frames cost about 0.62 s each against 0.41 s back to back: a
  link-throughput observation for the radio track.
- Next: per-suite pytest start-up (7 to 12 s each, three a job).
