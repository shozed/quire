#!/usr/bin/env bash
# Runs a command among the sources, on a Linux that has all it takes to compile and test Quire:
#   scripts/container.sh cargo test
#   scripts/container.sh cargo clippy --all-targets
# What is compiled stays from one time to the next. scripts/bundle.sh makes the packages by way of this.
set -euo pipefail
cd "$(dirname "$0")/.."
exec ../../scripts/container.sh quire-build "$@"
