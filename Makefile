.PHONY: build test clean lint fmt

IMAGE := mdless-rs-builder

build:
	docker build -t $(IMAGE) .
	docker create --name mdless-rs-extract $(IMAGE) 2>/dev/null || true
	mkdir -p dist
	docker cp mdless-rs-extract:/usr/local/bin/mdless-rs ./dist/mdless-rs
	docker rm mdless-rs-extract
	chmod +x ./dist/mdless-rs

test:
	docker build --target builder -t $(IMAGE)-test .
	docker run --rm $(IMAGE)-test cargo test

lint:
	cargo clippy -- -D warnings

fmt:
	cargo fmt -- --check

clean:
	rm -rf ./dist ./target
	-docker rmi $(IMAGE) $(IMAGE)-test 2>/dev/null
