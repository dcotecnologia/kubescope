.DEFAULT_GOAL := help

# rustup puts cargo in ~/.cargo/bin, which only shells opened after the install
# have on the PATH; look there when it is not on it
CARGO ?= $(or $(shell command -v cargo),$(HOME)/.cargo/bin/cargo)
# the Rust port: a Cargo workspace
RUST_MANIFEST := Cargo.toml
# the nextest profile (see .config/nextest.toml); CI uses `ci`
PROFILE ?= default
# the share of the lines the tests must run, which `make coverage` demands, as the 100%
# of the Python code did
COVERAGE_MIN ?= 100
# the tests to run alone: make test ARGS=name runs the ones whose name has it
ARGS ?=

.PHONY: help setup build dev lint format test coverage deny clean

help: ## List the available commands
	@awk 'BEGIN { FS = ":.*##" } /^[a-zA-Z0-9_-]+:.*##/ { printf "  %-12s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

build: ## Build the Rust port in release mode into target/
	$(CARGO) build --manifest-path $(RUST_MANIFEST) --workspace --release

dev: ## Run the app, link the extensions of the folders next to this one, and restart whenever the source changes
	$(CARGO) run --manifest-path $(RUST_MANIFEST) -p kubescope-dev

setup: ## Install the tools of the checks (rustfmt, clippy, nextest, llvm-cov, deny)
	rustup component add rustfmt clippy llvm-tools-preview
	$(CARGO) install --locked cargo-nextest cargo-llvm-cov cargo-deny

lint: ## Check the format with rustfmt, run clippy and build the docs, with every warning an error
	$(CARGO) fmt --manifest-path $(RUST_MANIFEST) --all --check
	$(CARGO) clippy --manifest-path $(RUST_MANIFEST) --workspace --all-targets -- -D warnings
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --manifest-path $(RUST_MANIFEST) --workspace --no-deps --document-private-items

format: ## Format the code with rustfmt
	$(CARGO) fmt --manifest-path $(RUST_MANIFEST) --all

test: ## Run the tests with nextest, each in its own process and in parallel, then the doc tests; make test ARGS=name runs only the ones with that name
	$(CARGO) nextest run --manifest-path $(RUST_MANIFEST) --workspace --profile $(PROFILE) $(ARGS)
	$(CARGO) test --manifest-path $(RUST_MANIFEST) --workspace --doc

coverage: ## Run the tests with coverage and fail below COVERAGE_MIN percent of the lines (the final gate; it is slow)
	$(CARGO) llvm-cov nextest --manifest-path $(RUST_MANIFEST) --workspace --profile $(PROFILE) --fail-under-lines $(COVERAGE_MIN)

deny: ## Check the dependencies: known vulnerabilities, licenses and where they come from
	$(CARGO) deny --manifest-path $(RUST_MANIFEST) check

clean: ## Remove the build artifacts
	$(CARGO) clean --manifest-path $(RUST_MANIFEST)
