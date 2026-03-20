.PHONY: build build-ascii build-graphics test clean lint fmt

# build (all features): fmt → lint → test → build
build: test
	cargo build --release --features ascii,graphics
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# build with ascii only (lightweight)
build-ascii: test
	cargo build --release --features ascii
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# build with graphics only
build-graphics: test
	cargo build --release --features graphics
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# test all feature combinations
test: lint
	cargo test
	cargo test --features ascii
	cargo test --features graphics
	cargo test --features ascii,graphics

# lint depends on fmt
lint: fmt
	cargo clippy --all-features -- -D warnings

# fmt runs first (feature-agnostic)
fmt:
	cargo fmt -- --check

# clean all artifacts
clean:
	rm -rf ./dist ./target
