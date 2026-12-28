#!/usr/bin/env bash
# What scripts/bundle.sh has done in the container of scripts/container.sh: it compiles for all the kinds of
# processor at once, and then makes all packages of what came out, such as
#   scripts/packages.sh fedora:x64 fedora:arm64 arch:x64 arch:arm64 debian:x64 debian:arm64
set -euo pipefail
cd "$(dirname "$0")/.."

# What `uname -m` says on each.
cpu_of() {
  case "$1" in x64) echo x86_64 ;; arm64) echo aarch64 ;; esac
}

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cpus=$(printf '%s\n' "$@" | cut -d : -f 2 | sort -u)
targets=()
for cpu in $cpus; do targets+=(--target "$(cpu_of "$cpu")-unknown-linux-gnu"); done
cargo build --release --locked "${targets[@]}"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
chmod 755 "$work"
for cpu in $cpus; do
  cp "$CARGO_TARGET_DIR/$(cpu_of "$cpu")-unknown-linux-gnu/release/quire" "$work/quire-linux-$cpu"
done

fedora() {
  rpmbuild -bb --quiet --build-in-place --nodeps --target "$(cpu_of "$1")" \
    --define "_topdir $work/fedora-$1" --define "_rpmdir $work/done" --define '_binary_payload w19T0.zstdio' \
    --define "quire_version $version" --define "quire_program $work/quire-linux-$1" \
    --define '_build_name_fmt %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm' packaging/fedora/quire.spec
}

debian() {
  scripts/debian.sh "$work/quire-linux-$1" "$1" "$work/done"
}

# makepkg does not want to be root. There is no pacman here, which it would only ask what is installed.
arch() {
  local own=$work/arch-$1
  mkdir -p "$own"
  chown nobody "$own"
  (cd packaging/arch && setpriv --reuid nobody --clear-groups env HOME="$own" BUILDDIR="$own" SRCDEST="$own" \
    PKGDEST="$own" PKGEXT=.pkg.tar.zst CARCH="$(cpu_of "$1")" PACMAN=true QUIRE_PROGRAM="$work/quire-linux-$1" \
    makepkg --force --nodeps)
  mv "$own"/*.pkg.tar.zst "$work/done/"
}

mkdir -p "$work/done" dist
making=()
for one in "$@"; do
  (set -e; "${one%:*}" "${one#*:}") > "$work/$one.log" 2>&1 &
  making+=($!)
done
failed=
for one in "$@"; do
  if ! wait "${making[0]}"; then
    echo "==> The package for $one could not be made:" >&2
    cat "$work/$one.log" >&2
    failed=1
  fi
  making=("${making[@]:1}")
done
if [ -n "$failed" ]; then exit 1; fi

# The programs alone are what a Quire that is not from a package updates itself with.
cp "$work"/quire-linux-* "$work"/done/* dist/
for file in "$work"/quire-linux-* "$work"/done/*; do
  chown --reference=. "dist/$(basename "$file")"
  echo "dist/$(basename "$file")"
done
