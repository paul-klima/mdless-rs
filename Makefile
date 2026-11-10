.PHONY: build release ci test lint fmt clean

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

# ci: everything CI runs (.github/workflows/ci.yml) — fmt, clippy on all
# targets for both feature sets, tests for both feature sets
ci: fmt lint test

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

# clean all artifacts
clean:
	rm -rf ./dist ./target
