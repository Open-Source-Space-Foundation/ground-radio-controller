# Agent Instructions

## Environment Setup

Tooling comes from the Nix flake (`flake.nix`); direnv loads it via `.envrc`, or
run commands under `nix develop -c <cmd>`. Entering the shell creates and syncs
the venv `./fprime-venv` (Python packages from `requirements.txt`)
automatically.

Build with Nix (`nix build .#firmware-v2`, `-v3`, `-v1`, `-v5e`) or
`make rust-build`; `make rust-run BOARD=v2` flashes a stick over a probe.
Lint and format with `make fmt` (runs the hooks defined via `git-hooks.nix` in
`flake.nix`), or run the sandboxed suite with `nix flake check`.

Entering the dev shell installs the `pre-commit` and `commit-msg` git hooks and
generates `.pre-commit-config.yaml` (skipped when `CI` is set). An agent shell
is non-interactive, so direnv never loads there. Load it once at session start
with `direnv export bash` (in Claude Code, a SessionStart hook that appends its
output to `$CLAUDE_ENV_FILE`), then commit with plain `git commit`. Without
that, `nix develop -c git commit ...` also works.

## Tests

The tests are located in `test/one-board/main_test.py`,
`test/two-board/main_test.py`, `test/two-board/long_test.py` and
`test/two-board-linux/usb_suspend_test.py`. `test/unit/` holds tests that need no
stick (a stub `probe-rs`); `make test1` runs them too. They run on real sticks described
by `bench.toml` (see `test/README.md`); `test/bench.py` is the one place that
knows how to reach, flash and reset them.

When you want to run unit tests, use the correct Make `bft` target (build,
flash, test). Run `make bft1` to run all one-board tests, `make bft1-main` to
run one-board main tests, and `make bft2` to run the two-board tests. The
`test*` targets run the same tests without building or flashing.

Every test fails if a stick reboots while it runs. Mark a test that reboots a
stick on purpose with `@pytest.mark.reboots`, and one that only applies to one
chip family with `@pytest.mark.family("rp2350")` or `("stm32")`.

When you are writing tests:

- Keep them *as concise as possible*
- No test should EVER be skipped.
- Each test should only test ONE THING. And do the minimal amount to test that
  one thing.

When you are writing code, overall, try to minimize the size of the overall
diff relative to upstream.

## Agent skills

### Issue tracker

Issues live in GitHub Issues
(Open-Source-Space-Foundation/ground-radio-controller), via the `gh` CLI. See
`docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See
`docs/agents/domain.md`.

## Rust workspace

`crates/` holds the firmware: Rust and Embassy for the v1, v2, v3 and v5e
sticks (see `CONTRIBUTING.md`; the design is in `research/rust-spike/` and
`docs/adr/`). `make rust-check` and `make rust-test` run its checks, and the
HIL tests above flash what `nix build .#firmware-<board>` makes.
