#!/usr/bin/env bash
# Runs a command among the sources of an app, on a Linux that has all it takes to compile it. For the
# scripts/container.sh of the apps, which call this from their folder with the name that the tools and
# what is compiled are kept under:
#   ../../scripts/container.sh quire-build cargo test
# The tools are those of packaging/build/Containerfile there, and scripts/in_container.sh runs the command.
set -euo pipefail
name=$1
shift
app=$(basename "$PWD")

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
image=$name:$(cksum packaging/build/Containerfile | cut -d ' ' -f 1)
if ! $engine image inspect "$image" > /dev/null 2>&1; then
  echo "==> Fetching the tools, which takes a few minutes and is only done once" >&2
  $engine build -t "$image" -f packaging/build/Containerfile packaging/build >&2
fi
exec $engine run --rm "${size[@]+"${size[@]}"}" -v "$(cd ../.. && pwd):/src" -v "$name:/build" -w "/src/apps/$app" \
  "$image" bash scripts/in_container.sh "$@"
