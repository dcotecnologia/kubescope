.DEFAULT_GOAL := help

# rustup puts cargo in ~/.cargo/bin, which only shells opened after the install
# have on the PATH; look there when it is not on it
CARGO ?= $(or $(shell command -v cargo),$(HOME)/.cargo/bin/cargo)
# the Rust port: a Cargo workspace
RUST_MANIFEST := Cargo.toml

.PHONY: help build dev lint format test clean

help: ## List the available commands
	@awk 'BEGIN { FS = ":.*##" } /^[a-zA-Z0-9_-]+:.*##/ { printf "  %-12s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

build: ## Build the Rust port in release mode into target/
	$(CARGO) build --manifest-path $(RUST_MANIFEST) --workspace --release

dev: ## Run the app, link the extensions of the folders next to this one, and restart whenever the source changes
	$(CARGO) run --manifest-path $(RUST_MANIFEST) -p kubescope-dev

lint: ## Check the format with rustfmt and run clippy, with every warning an error
	$(CARGO) fmt --manifest-path $(RUST_MANIFEST) --all --check
	$(CARGO) clippy --manifest-path $(RUST_MANIFEST) --workspace --all-targets -- -D warnings

format: ## Format the code with rustfmt
	$(CARGO) fmt --manifest-path $(RUST_MANIFEST) --all

test: ## Run the tests (no cluster needed: they use a fake one)
	$(CARGO) test --manifest-path $(RUST_MANIFEST) --workspace

clean: ## Remove the build artifacts
	$(CARGO) clean --manifest-path $(RUST_MANIFEST)
