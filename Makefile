.PHONY: build release ci test lint fmt msrv clean

# All cargo invocations run at nice level 10 so the machine stays responsive.
# Override with `make NICE= <target>` to run at normal priority, or set CARGO
# to use a different cargo binary/toolchain (e.g. `make CARGO="cargo +1.88" ci`).
NICE  ?= nice -n 10
CARGO ?= $(NICE) cargo

# build: fast release build only — it does NOT run checks.
# `make ci` is the quality gate; `make release` runs ci and then build.
build:
	$(CARGO) build --locked --release --features ascii
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# release: full quality gate, then the release build
release: ci build

# ci: the local quality gate — fmt, clippy on all targets for both feature
# sets, tests for both feature sets, and the MSRV check (skipped when the
# MSRV toolchain is not installed). CI (.github/workflows/ci.yml) runs the
# same, plus a full test run with the MSRV toolchain in a separate job.
ci: fmt lint test msrv

# test both feature sets (plain `cargo test` skips all mermaid/ascii tests)
test:
	$(CARGO) test --locked
	$(CARGO) test --locked --features ascii

# clippy on all targets (incl. tests) for both feature sets;
# clippy.toml permits unwrap/expect/panic/print inside tests
lint:
	$(CARGO) clippy --locked --all-targets -- -D warnings
	$(CARGO) clippy --locked --all-targets --features ascii -- -D warnings

# formatting check (feature-agnostic)
fmt:
	$(CARGO) fmt -- --check

# MSRV check: `cargo check` on all targets for both feature sets with the
# toolchain matching rust-version in Cargo.toml (an installed `1.88.0-...`
# or `1.88-...` toolchain). Skipped, not failed, when no such toolchain is
# installed; this target never installs one.
MSRV := $(shell sed -n 's/^rust-version *= *"\(.*\)"/\1/p' Cargo.toml)
msrv:
	@tc=$$(rustup toolchain list 2>/dev/null | grep -Eo '^$(subst .,\.,$(MSRV))(\.0)?-[^ ]+' | head -n 1); \
	if [ -z "$$tc" ]; then \
		echo "msrv: SKIPPED, Rust $(MSRV) toolchain not installed (rustup toolchain install $(MSRV))"; \
	else \
		echo "msrv: checking with $$tc"; \
		$(NICE) cargo +$$tc check --locked --all-targets && \
		$(NICE) cargo +$$tc check --locked --all-targets --features ascii; \
	fi

# clean all artifacts
clean:
	rm -rf ./dist ./target
