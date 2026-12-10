.DEFAULT_GOAL := help

CARGO ?= cargo
PYTHON ?= python3

.PHONY: help run dev watch build release check test fmt fmt-check clippy verify bundle bundle-debug clean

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

clean:
	$(CARGO) clean
