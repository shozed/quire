#!/usr/bin/env bash
# Runs a command among the sources, on a Linux that has all it takes to compile and test Quire:
#   scripts/container.sh cargo test
#   scripts/container.sh cargo clippy --all-targets
# What is compiled stays from one time to the next. scripts/bundle.sh makes the packages by way of this.
set -euo pipefail
cd "$(dirname "$0")/.."

# The first that is there and running. That of Apple has a machine for each container, which is as large as
# it is told to be; the others share one, whose size is set where it is made.
size=()
if [ "$(uname -s)" = Darwin ] && command -v container > /dev/null; then
  engine=container
  container system status > /dev/null 2>&1 || container system start
  size=(--cpus "$(sysctl -n hw.ncpu)" --memory "$(($(sysctl -n hw.memsize) / 2 / 1024 / 1024 / 1024))g")
elif podman info > /dev/null 2>&1; then
  engine=podman
  size=(--security-opt label=disable)
elif docker info > /dev/null 2>&1; then
  engine=docker
else
  echo "This takes a container here, and none of the tools for that is running:" >&2
  if [ "$(uname -s)" = Darwin ]; then
    echo "  brew install container" >&2
    echo "  brew install podman && podman machine init --memory 12288 && podman machine start" >&2
  else
    echo "  Podman or Docker, from the packages of your system" >&2
  fi
  exit 1
fi

# The tools are only fetched anew when the file that lists them has changed.
name=quire-build:$(cksum packaging/build/Containerfile | cut -d ' ' -f 1)
if ! $engine image inspect "$name" > /dev/null 2>&1; then
  echo "==> Fetching the tools, which takes a few minutes and is only done once" >&2
  $engine build -t "$name" -f packaging/build/Containerfile packaging/build >&2
fi
exec $engine run --rm "${size[@]+"${size[@]}"}" -v "$(cd ../.. && pwd):/src" -v quire-build:/build -w /src/apps/linux "$name" \
  bash scripts/in_container.sh "$@"
