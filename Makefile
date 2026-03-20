.PHONY: build build-mermaid test test-mermaid clean lint lint-mermaid fmt

IMAGE := mdless-rs-builder

build:
	docker build -t $(IMAGE) .
	docker create --name mdless-rs-extract $(IMAGE) 2>/dev/null || true
	mkdir -p dist
	docker cp mdless-rs-extract:/usr/local/bin/mdless-rs ./dist/mdless-rs
	docker rm mdless-rs-extract
	chmod +x ./dist/mdless-rs

build-mermaid:
	docker build --build-arg FEATURES=mermaid -t $(IMAGE)-mermaid .
	docker create --name mdless-rs-extract $(IMAGE)-mermaid 2>/dev/null || true
	mkdir -p dist
	docker cp mdless-rs-extract:/usr/local/bin/mdless-rs ./dist/mdless-rs-mermaid
	docker rm mdless-rs-extract
	chmod +x ./dist/mdless-rs-mermaid

test:
	docker build --target builder -t $(IMAGE)-test .
	docker run --rm $(IMAGE)-test cargo test

test-mermaid:
	docker build --target builder --build-arg FEATURES=mermaid -t $(IMAGE)-test-mermaid .
	docker run --rm $(IMAGE)-test-mermaid cargo test --features mermaid

lint:
	docker build --target builder -t $(IMAGE)-test .
	docker run --rm $(IMAGE)-test cargo clippy -- -D warnings

lint-mermaid:
	docker build --target builder --build-arg FEATURES=mermaid -t $(IMAGE)-test-mermaid .
	docker run --rm $(IMAGE)-test-mermaid cargo clippy --features mermaid -- -D warnings

fmt:
	docker build --target builder -t $(IMAGE)-test .
	docker run --rm $(IMAGE)-test cargo fmt -- --check

clean:
	rm -rf ./dist ./target
	-docker rmi $(IMAGE) $(IMAGE)-mermaid $(IMAGE)-test $(IMAGE)-test-mermaid 2>/dev/null
