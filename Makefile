.PHONY: build test clean

IMAGE := mdless-builder

build:
	docker build -t $(IMAGE) .
	docker create --name mdless-extract $(IMAGE) 2>/dev/null || true
	docker cp mdless-extract:/usr/local/bin/mdless ./mdless
	docker rm mdless-extract
	chmod +x ./mdless

test:
	docker build --target builder -t $(IMAGE)-test .
	docker run --rm $(IMAGE)-test cargo test

clean:
	rm -f ./mdless
	-docker rmi $(IMAGE) $(IMAGE)-test 2>/dev/null
