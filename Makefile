.PHONY: build build-mermaid clean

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

clean:
	rm -rf ./dist ./target
	-docker rmi $(IMAGE) $(IMAGE)-mermaid 2>/dev/null
