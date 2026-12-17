#!/bin/sh
# Runs inside the container (see Dockerfile): checks, tests and builds the Rust
# workspace from the source mounted in /work, the same steps as `make lint`,
# `make test` and `make build`.
set -eu

# the packages of the dependencies are kept in a volume, between runs
export CARGO_HOME=/tmp/cargo-cache

make lint
make test
make build
