.DEFAULT_GOAL := help

CARGO ?= cargo
PYTHON ?= python3

.PHONY: help run dev watch build release check test fmt fmt-check clippy verify bundle bundle-debug clean web web-dev web-test docker-build docker-up docker-down

help:
	@printf '%s\n' \
		'make run          Launch the debug app' \
		'make dev          Rebuild and relaunch on source or asset changes' \
		'make watch        Alias for make dev' \
		'make build        Build the debug binary' \
		'make release      Build the optimized binary' \
		'make check        Check all Cargo targets' \
		'make test         Run the test suite' \
		'make fmt          Format Rust sources' \
		'make fmt-check    Check formatting' \
		'make clippy       Lint all Cargo targets' \
		'make verify       Check formatting, lint, and run tests' \
		'make bundle       Build and sign the release macOS app bundle' \
		'make bundle-debug Build and sign the debug macOS app bundle' \
		'make web          Run the standalone web server on port 8080' \
		'make web-dev      Run the web server with live reload (port 8081 if free)' \
		'make web-test     Run the web and shared storage tests' \
		'make docker-build Build the S3UI web image' \
		'make docker-up    Build and start S3UI Web with Compose' \
		'make docker-down  Stop the Compose services' \
		'make clean        Remove Cargo build output'

run:
	$(CARGO) run --locked

dev:
	$(PYTHON) scripts/dev.py "$(CARGO)"

watch: dev

build:
	$(CARGO) build --locked

release:
	$(CARGO) build --locked --release

check:
	$(CARGO) check --locked --all-targets

test:
	$(CARGO) test --locked

fmt:
	$(CARGO) fmt --all

fmt-check:
	$(CARGO) fmt --all -- --check

clippy:
	$(CARGO) clippy --locked --all-targets -- -D warnings

verify: fmt-check clippy test

bundle:
	CARGO="$(CARGO)" scripts/bundle-macos.sh release

bundle-debug:
	CARGO="$(CARGO)" scripts/bundle-macos.sh debug

web:
	$(CARGO) run --locked --no-default-features --features web --bin s3ui-web

web-dev:
	$(PYTHON) scripts/dev.py "$(CARGO)" --web

web-test:
	$(CARGO) test --locked --no-default-features --features web

docker-build:
	docker compose build

docker-up:
	docker compose up --build -d

docker-down:
	docker compose down

clean:
	$(CARGO) clean
