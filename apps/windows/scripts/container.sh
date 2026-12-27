#!/usr/bin/env bash
# Runs a command among the sources, on a Linux that has all it takes to compile Quire for Windows:
#   scripts/container.sh cargo check --target aarch64-pc-windows-gnullvm
# What is compiled stays from one time to the next. scripts/bundle.sh makes the programs by way of this.
set -euo pipefail
cd "$(dirname "$0")/.."
exec ../../scripts/container.sh quire-build-windows "$@"
