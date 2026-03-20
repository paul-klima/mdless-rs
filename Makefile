.PHONY: build build-no-mermaid test clean lint fmt

# build (all features): fmt → lint → test → build
build: test
	cargo build --release --features mermaid
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# build without mermaid: fmt → lint → test → build
build-no-mermaid: test
	cargo build --release
	mkdir -p dist
	cp target/release/mdless-rs ./dist/mdless-rs

# test (all features) depends on lint
test: lint
	cargo test --features mermaid

# lint depends on fmt
lint: fmt
	cargo clippy --features mermaid -- -D warnings

# fmt runs first (feature-agnostic)
fmt:
	cargo fmt -- --check

# clean all artifacts
clean:
	rm -rf ./dist ./target
