.PHONY: build test clean lint fmt

IMAGE := mdless-builder

build:
	docker build -t $(IMAGE) .
	docker create --name mdless-extract $(IMAGE) 2>/dev/null || true
	mkdir -p dist
	docker cp mdless-extract:/usr/local/bin/mdless ./dist/mdless
	docker rm mdless-extract
	chmod +x ./dist/mdless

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
