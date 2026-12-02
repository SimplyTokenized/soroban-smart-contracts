.PHONY: all test build fmt clean

# Default target
all: test

# Run tests
test: build
	cargo test

# Build the contract
# SEP-55: source_repo metadata is embedded in `contractmetav0` so the deployed
# WASM is resolvable to this repository (attestation via the release workflow).
# Release builds: add --meta home_domain=<domain> if a SEP-1 stellar.toml exists.
META_REPO := github:SimplyTokenized/soroban-smart-contracts

build:
	stellar contract build --meta source_repo=$(META_REPO)
	@ls -l ../target/wasm32v1-none/release/*.wasm 2>/dev/null || ls -l target/wasm32v1-none/release/*.wasm

# Format code
fmt:
	cargo fmt --all

# Clean build artifacts
clean:
	cargo clean