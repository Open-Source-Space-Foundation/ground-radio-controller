SHELL := /bin/bash
.SHELLFLAGS = -euo pipefail -c

# Parallelize 2-board flash
MAKEFLAGS := --jobs=2

ifndef GRC_NIX_SHELL
$(error Not in the Nix shell. Use direnv, `nix develop`, or `nix develop -c make ...`)
endif

.PHONY: help
help: ## Display this help.
	@awk 'BEGIN {FS = ":.*##"; printf "\nUsage:\n  make \033[36m<target>\033[0m\n"} /^[a-zA-Z_0-9-]+:.*?##/ { printf "  \033[36m%-15s\033[0m %s\n", $$1, $$2 } /^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) } ' $(MAKEFILE_LIST)

.PHONY: clean
clean: ## Remove all gitignored files except bench.toml
	git clean -dfX -e '!bench.toml'

##@ Development

.PHONY: fmt
fmt: ## Lint and format files
	@pre-commit run --all-files

##@ Rust (see research/rust-spike)

# The firmware version is the commit hash, or <hash>-dirty for a tree with
# uncommitted changes (architecture section 10).
GRC_VERSION ?= $(shell git rev-parse HEAD)$(shell git diff --quiet HEAD -- . || echo -dirty)
export GRC_VERSION

.PHONY: rust-check rust-test rust-build rust-run rust-repro rust-no-panic rust-miri rust-fuzz rust-kani rust-kani-slow
rust-check: ## Format, lint and document the Rust workspace
	cargo fmt --check
	# A plain cargo command runs the portable crates (`default-members` in
	# Cargo.toml); each crate that needs its own run is named below.
	cargo clippy --all-targets -- -Dwarnings
	RUSTDOCFLAGS=-Dwarnings cargo doc --no-deps
	# Its own run too: criterion turns on serde's `std`, which `ssmarshal` (in
	# embassy-usb) cannot build with.
	cargo clippy -p grc-board --all-targets -- -Dwarnings
	RUSTDOCFLAGS=-Dwarnings cargo doc --no-deps -p grc-board
	# One run per chip: the RP2350 and STM32 HALs set different interrupt
	# priority features, which cargo would unify in a single run.
	GRC_VERSION=check cargo clippy -p grc-board-v1 --target thumbv8m.main-none-eabihf -- -Dwarnings
	GRC_VERSION=check cargo clippy -p grc-board-v2 --target thumbv8m.main-none-eabihf -- -Dwarnings
	GRC_VERSION=check cargo clippy -p grc-board-v3 --target thumbv8m.main-none-eabihf -- -Dwarnings
	GRC_VERSION=check cargo clippy -p grc-board-v5e --target thumbv8m.main-none-eabihf -- -Dwarnings
	cargo clippy -p grc-boot-rp2350 --target thumbv8m.main-none-eabihf -- -Dwarnings
	cargo clippy -p grc-boot-stm32u5 --target thumbv8m.main-none-eabihf -- -Dwarnings

# `no-panic` needs unwinding: with `panic = abort` its guard never fires.
rust-no-panic: ## Link the input-handling functions with a no-panic proof
	cargo build --release --examples --features no-panic -p grc-ccsds -p grc-fprime \
		--config 'profile.release.panic="unwind"'

rust-miri: ## Run the Rust tests under Miri (pinned nightly from the flake)
	nix develop .#nightly -c cargo miri test --locked

# Each target for FUZZ_SECONDS, default 60.
rust-fuzz: ## Fuzz the TC detector and the command decoder
	scripts/fuzz.sh "$${FUZZ_SECONDS:-60}"

# The driver proofs over init and a packet read take 7 to 13 minutes each, and
# the two SetTx timeout proofs about 4 each on a hosted runner, more than the
# CI job's 30 minutes leave, so they run nightly.
KANI_SLOW := init_never_keys_rf a_packet_read_never_keys_rf \
	a_send_keys_the_chip_only_with_a_tx_timeout a_send_the_chip_timed_out_fails
KANI_RADIO = $(shell grep -A2 'kani::proof' crates/grc-radio/src/sx126x/proofs.rs | sed -n 's/^fn \([a-z0-9_]*\).*/\1/p')

rust-kani: ## Run the Kani proofs but the slow ones (Kani from the flake)
	cargo-kani -p grc-stick
	cargo-kani -p grc-radio $(foreach h,$(filter-out $(KANI_SLOW),$(KANI_RADIO)),--harness $(h))

rust-kani-slow: ## Run the slow Kani proofs (nightly)
	cargo-kani -p grc-radio $(foreach h,$(KANI_SLOW),--harness $(h))

rust-test: ## Run the Rust tests on the host
	cargo nextest run
	cargo nextest run -p grc-board
	cargo test -p grc-bench --benches
	cargo test --doc

rust-build: ## Build the firmware and bootloaders of every stick (needs flip-link)
	cargo build --release -p grc-boot-rp2350 --no-default-features --features board-v1 --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-boot-rp2350 --no-default-features --features board-v2 --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-boot-rp2350 --no-default-features --features board-v5e --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-boot-stm32u5 --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-board-v2 --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-board-v3 --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-board-v5e --target thumbv8m.main-none-eabihf
	cargo build --release -p grc-board-v1 --target thumbv8m.main-none-eabihf

# The crate and the probe-rs chip come from crates/boards.toml.
BOARD ?= v2
rust-run: ## Flash a stick over the probe and show RTT: make rust-run BOARD=v1|v2|v3|v5e
	@set -e; \
	field() { python3 -c 'import sys, tomllib; print(tomllib.load(open("crates/boards.toml", "rb"))[sys.argv[1]][sys.argv[2]])' $(BOARD) $$1; }; \
	GRC_VERSION=dev CARGO_TARGET_THUMBV8M_MAIN_NONE_EABIHF_RUNNER="probe-rs run --chip $$(field chip)" \
	cargo run --release -p $$(field crate) --target thumbv8m.main-none-eabihf

rust-repro: ## Check that a second Nix build of each stick's firmware is identical
	for kind in v1 v2 v3 v5e; do \
		nix build ".#firmware-$$kind" --no-link && nix build ".#firmware-$$kind" --rebuild --no-link || exit 1; \
	done

##@ Hardware-in-the-loop (bench described by $(BENCH); see test/README.md)

# The bench file. CI runners set BENCH in their environment.
BENCH ?= bench.toml
# NEAR=<build> makes the stick with that CI build stick one (the GDS side).
BENCH_PY = python test/bench.py --bench "$(BENCH)" $(if $(NEAR),--near "$(NEAR)")

.PHONY: check-no-gds
check-no-gds:
	@if pgrep -f '[f]prime-gds|[f]prime_gds' 2>/dev/null 1>&2; then \
		echo 'There are running GDS processes which will interfere with tests.' \
			'Please kill with `pkill -f "[f]prime-gds|[f]prime_gds"`' 1>&2; \
		exit 1; \
	fi

.PHONY: images
images: ## Build every bench stick's image into hil-images/
	$(BENCH_PY) build

.PHONY: install-images
install-images: ## Install the Rust images in SRC (a directory of <name>-rust.elf files) into hil-images/
	$(BENCH_PY) install "$(SRC)"

.PHONY: gds
gds: check-no-gds ## Run a GDS with the web UI on stick one
	$(BENCH_PY) gds

.PHONY: recover
recover: ## Bring back sticks and probes that are off USB or do not answer (CI runner)
	$(BENCH_PY) recover

.PHONY: flash1 flash2only flash2
flash1: ## Flash stick one with its image from hil-images/
	$(BENCH_PY) flash one
flash2only:
	$(BENCH_PY) flash two
# One after the other: the bench's USB hub is shared by both probes, and
# flashing both at once timed out on it (a flash cut short leaves a stick dead).
flash2: ## Flash both sticks
	$(MAKE) flash1
	$(MAKE) flash2only

TEST_TARGETS := test1 test1-main test2 test2-main test2-long test2-linux
# The unit tests need no stick, so they ride along with the one-board run.
test1: PYTEST_TESTS := test/one-board test/unit
test1-main: PYTEST_TESTS := test/one-board/main_test.py
test2: PYTEST_TESTS := test/two-board
test2-main: PYTEST_TESTS := test/two-board/main_test.py
test2-long: PYTEST_TESTS := test/two-board/long_test.py
test2-linux: PYTEST_TESTS := test/two-board-linux

.PHONY: $(TEST_TARGETS)
$(TEST_TARGETS): check-no-gds ## Run tests on flashed sticks (test1, test2, -main, -long, -linux)
	$(BENCH_PY) test -- $(PT_ARGS) $(PYTEST_TESTS)

# Build, flash, then test. Sub-makes keep the steps in order under --jobs.
BFT_TARGETS := bft1 bft1-main bft2 bft2-main bft2-long bft2-linux
.PHONY: $(BFT_TARGETS)
bft1 bft1-main: ## Build, flash and test (bft1, bft2, -main, -long, -linux)
	$(MAKE) images
	$(MAKE) flash1
	$(MAKE) $(patsubst bft%,test%,$@)
bft2 bft2-main bft2-long bft2-linux:
	$(MAKE) images
	$(MAKE) flash2
	$(MAKE) $(patsubst bft%,test%,$@)

gdb1 attach1: STICK := one
gdb2 attach2: STICK := two

# probe-args prints several flags, so $$probe is left unquoted on purpose.
.PHONY: gdb1 gdb2
gdb1 gdb2: ## Debug a stick over its probe
	probe=$$($(BENCH_PY) probe-args $(STICK)); elf=$$($(BENCH_PY) elf $(STICK)); \
	probe-rs gdb --gdb gdb-multiarch $$probe "$$elf"

.PHONY: attach1 attach2
attach1 attach2: ## Stream a stick's RTT log over its probe
	probe=$$($(BENCH_PY) probe-args $(STICK)); elf=$$($(BENCH_PY) elf $(STICK)); \
	probe-rs attach $$probe "$$elf"
