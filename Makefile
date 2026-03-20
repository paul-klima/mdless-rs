.PHONY: build build-no-mermaid test clean lint fmt

IMAGE := mdless-rs-builder

# build (all features): fmt → lint → test → build
build: test
	docker build --build-arg BUILD_FEATURES="--features mermaid" -t $(IMAGE) .
	docker create --name mdless-rs-extract $(IMAGE) 2>/dev/null || true
	mkdir -p dist
	docker cp mdless-rs-extract:/usr/local/bin/mdless-rs ./dist/mdless-rs
	docker rm mdless-rs-extract
	chmod +x ./dist/mdless-rs

# build without mermaid: fmt → lint → test → build
build-no-mermaid: test
	docker build -t $(IMAGE) .
	docker create --name mdless-rs-extract $(IMAGE) 2>/dev/null || true
	mkdir -p dist
	docker cp mdless-rs-extract:/usr/local/bin/mdless-rs ./dist/mdless-rs
	docker rm mdless-rs-extract
	chmod +x ./dist/mdless-rs

# test (all features) depends on lint
test: lint
	docker build --target builder -t $(IMAGE) .
	docker run --rm $(IMAGE) cargo test --features mermaid

# lint depends on fmt
lint: fmt
	docker build --target builder -t $(IMAGE) .
	docker run --rm $(IMAGE) cargo clippy --features mermaid -- -D warnings

# fmt runs in Docker (feature-agnostic)
fmt:
	docker build --target builder -t $(IMAGE) .
	docker run --rm $(IMAGE) cargo fmt -- --check

# clean all artifacts and Docker images
clean:
	rm -rf ./dist ./target
	-docker rmi $(IMAGE) 2>/dev/null
