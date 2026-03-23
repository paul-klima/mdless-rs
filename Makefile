.PHONY: build test clean lint fmt

# build: fmt → lint → test → build
build: test
	cargo build --release --features ascii
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# test all feature combinations
test: lint
	cargo test
	cargo test --features ascii

# lint depends on fmt
lint: fmt
	cargo clippy --features ascii -- -D warnings

# fmt runs first (feature-agnostic)
fmt:
	cargo fmt -- --check

# clean all artifacts
clean:
	rm -rf ./dist ./target
