#!/usr/bin/env bash
# What scripts/bundle.sh has done in the container of scripts/container.sh: it compiles for the kinds of
# processor that it is given, at once, such as
#   scripts/programs.sh x64 arm64
set -euo pipefail
cd "$(dirname "$0")/.."

# What `uname -m` says on each.
cpu_of() {
  case "$1" in x64) echo x86_64 ;; arm64) echo aarch64 ;; esac
}

targets=()
for kind in "$@"; do targets+=(--target "$(cpu_of "$kind")-pc-windows-gnullvm"); done

# Microsoft's compiler for the shaders of GPUI only runs on Windows, so what it made of them is kept here. With
# those of another GPUI, Quire would draw wrongly or not at all.
cargo fetch --locked "${targets[@]}"
gpui=$(sed -n '/^name = "gpui-pre-d3d11"$/{n;s/^version = "\(.*\)"/\1/p;}' Cargo.lock)
now=$(cat "$CARGO_HOME"/registry/src/*/"gpui-pre-d3d11-$gpui/src/shaders.hlsl" | sha256sum | cut -d ' ' -f 1)
if [ "$now" != "$(cat packaging/shaders/made-from.txt)" ]; then
  echo "GPUI $gpui has other shaders than those in packaging/shaders. On Windows, run" >&2
  echo "  powershell -ExecutionPolicy Bypass -File scripts\\shaders.ps1" >&2
  echo "and commit what it changes there." >&2
  exit 1
fi
export GPUI_SHADERS_DIR=$PWD/packaging/shaders

cargo build --release --locked "${targets[@]}"
for kind in "$@"; do
  mkdir -p "dist/Quire-$kind"
  for made in "dist/Quire-$kind/quire.exe" "dist/quire-windows-$kind.exe"; do
    cp "$CARGO_TARGET_DIR/$(cpu_of "$kind")-pc-windows-gnullvm/release/quire.exe" "$made"
    echo "Made $made"
  done
  chown -R --reference=. "dist/Quire-$kind" "dist/quire-windows-$kind.exe"
done
