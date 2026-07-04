# TeleSwap CLI build & verification pipeline.

CARGO ?= cargo
DOCKER ?= docker
BIN := target/release/teleswap

.PHONY: build test lint fmt smoke docker-build docker-test docker-smoke \
        vendor-assets audit clean help

help: ## Show this help
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) | \
	  awk 'BEGIN {FS = ":.*?## "}; {printf "  %-16s %s\n", $$1, $$2}'

build: ## Release build
	$(CARGO) build --release

test: ## Full test suite (unit + wiremock + assert_cmd); never hits live endpoints
	$(CARGO) test --all

lint: ## fmt check + clippy with -D warnings
	$(CARGO) fmt --check
	$(CARGO) clippy --all-targets -- -D warnings

fmt: ## Apply formatting
	$(CARGO) fmt

smoke: build ## Live READ-ONLY smoke test against the mainnet API
	scripts/smoke.sh $(BIN)

audit: ## Dependency vulnerability + license checks
	$(CARGO) audit
	$(CARGO) deny check licenses

docker-build: ## Build the runtime image
	$(DOCKER) build -t teleswap-cli .

docker-test: ## Full verification pipeline in a container (lint+test+build+smoke+audit)
	$(DOCKER) build -f Dockerfile.test -t teleswap-cli-test .
	$(DOCKER) run --rm teleswap-cli-test

docker-smoke: docker-build ## Live read-only smoke via the runtime image
	$(DOCKER) run --rm --entrypoint /bin/sh teleswap-cli -c 'teleswap networks -o json' | head -c 200

vendor-assets: ## Re-vendor ABIs + configs from the @teleportdao npm packages
	scripts/vendor-assets.sh

clean:
	$(CARGO) clean
