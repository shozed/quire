#!/usr/bin/env bash
# Runs a command among the sources of an app, on a Linux that has all it takes to compile it. For the
# scripts/container.sh of the apps, which call this from their folder with the name that the tools and
# what is compiled are kept under:
#   ../../scripts/container.sh quire-build cargo test
# The tools are those of packaging/build/Containerfile there, and scripts/in_container.sh runs the command.
# Nothing that it starts for this goes on running afterwards, whether it worked, failed or was stopped by Ctrl-C.
set -euo pipefail
name=$1
shift
app=$(basename "$PWD")

engine="" container="" running="" began=""
finish() {
  # Once is enough to stop it, and a second Ctrl-C must not leave half of it behind.
  trap '' INT TERM
  if [ -n "$running" ]; then
    kill "$running" 2> /dev/null || true
    # The command may not listen to that. Its container may still be about to be made, or outlast what started it.
    for _ in {1..20}; do
      if [ -n "$container" ]; then $engine rm --force "$container" > /dev/null 2>&1 || true; fi
      if ! kill -0 "$running" 2> /dev/null &&
        { [ -z "$container" ] || ! $engine inspect "$container" > /dev/null 2>&1; }; then break; fi
      sleep 0.5
    done
  fi
  # Others may have come to use it since.
  if [ -n "$began" ] && [ -z "$(docker ps --quiet 2> /dev/null; orbctl list --running --quiet 2> /dev/null)" ]; then
    orbctl stop > /dev/null 2>&1 || true
  fi
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Runs something that Ctrl-C can end at once. The shell would otherwise wait for it before it looks at the trap.
attended() {
  "$@" &
  running=$!
  local status=0
  wait "$running" || status=$?
  running=""
  return "$status"
}

# On a Mac that is OrbStack, whose tools are found even where the shell does not know them yet. Elsewhere, and
# without it, it is the first that is running.
options=()
orbstack=/Applications/OrbStack.app/Contents/MacOS
if [ "$(uname -s)" = Darwin ] && [ -d "$orbstack" ]; then
  engine=docker
  export PATH="$PATH:$orbstack/bin:$orbstack/xbin" DOCKER_HOST="unix://$HOME/.orbstack/run/docker.sock"
  if [ ! -d "$HOME/.orbstack" ]; then
    echo "OrbStack has not been set up yet. Open it once, and then do this again." >&2
    exit 1
  fi
  if ! orbctl status > /dev/null 2>&1; then
    began=1
    orbctl start >&2
    for _ in {1..60}; do
      if docker info > /dev/null 2>&1; then break; fi
      sleep 0.5
    done
  fi
elif podman info > /dev/null 2>&1; then
  engine=podman
  options=(--security-opt label=disable)
elif docker info > /dev/null 2>&1; then
  engine=docker
else
  echo "This takes a container here, and none of the tools for that is running:" >&2
  if [ "$(uname -s)" = Darwin ]; then
    echo "  brew install orbstack, and open it once" >&2
  else
    echo "  Podman or Docker, from the packages of your system" >&2
  fi
  exit 1
fi

# The tools are only fetched anew when the file that lists them has changed.
image=$name:$(cksum packaging/build/Containerfile | cut -d ' ' -f 1)
if ! $engine image inspect "$image" > /dev/null 2>&1; then
  echo "==> Fetching the tools, which takes a few minutes and is only done once" >&2
  attended $engine build -t "$image" -f packaging/build/Containerfile packaging/build >&2
fi
container=$name-$$
attended $engine run --rm --name "$container" "${options[@]+"${options[@]}"}" \
  -v "$(cd ../.. && pwd):/src" -v "$name:/build" -w "/src/apps/$app" \
  "$image" bash scripts/in_container.sh "$@"
