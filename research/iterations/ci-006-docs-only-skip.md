# Iteration 006 — Skip Build And Bench On Docs-Only PRs

- **Date (UTC):** 2026-12-05T01:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `d4ca980` | boards: none (CI only)

## What We Tried

A pull request that touched only `docs/`, `research/` or markdown still
built four boards and used the bench. A `changes` job lists the PR's files
against its base (a failed diff fails the job, so an error never reads as
docs-only); pushes always build, because main's artifacts are the peer images.
`build` and `hil` skip when only docs changed.

The ruleset on main requires `build (<board>)` and `hil (<board>)` by name,
and a skipped matrix job reports under its unexpanded name, so the first
version would have left those checks waiting forever. A `skipped` job now
reports the six names as passed on a docs-only PR.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_docs_pr_s` | 926.5 | 52 | -94.39% | n/a | 1 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

One run is enough: the work skipped is fixed and the remaining job is `fmt`.
A throwaway docs-only pull request showed all eight required check names
passing, the build and bench jobs skipped, and 52 s of wall time. The
baseline column is the original all-PR median, since a docs-only PR had no
baseline of its own.

## Takeaways & Next Idea

- The required names are now written in two places (the ruleset and the
  `skipped` matrix); changing a board needs both.
- Code PRs are unchanged at about 574 s. Next: the build-only dev shell.
